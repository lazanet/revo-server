//! STUN message framing (RFC 5389) with the TURN methods of RFC 5766, and the
//! hashes long-term credentials need.
//!
//! The constants are protocol facts. The PES 2021 client's TURN code reports
//! RFC error codes (401, 437, 438, 441 are the ones its handler names) and
//! derives its integrity key from `username:realm:password`, so this follows
//! the RFC; which optional attributes the client sends is not read, and the
//! server ignores attributes it does not know instead of refusing them.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use md5::{Digest as _, Md5};

pub const MAGIC_COOKIE: u32 = 0x2112_A442;
pub const HEADER_LEN: usize = 20;

pub const BINDING: u16 = 0x001;
pub const ALLOCATE: u16 = 0x003;
pub const REFRESH: u16 = 0x004;
pub const SEND: u16 = 0x006;
pub const DATA: u16 = 0x007;
pub const CREATE_PERMISSION: u16 = 0x008;
pub const CHANNEL_BIND: u16 = 0x009;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Request,
    Indication,
    Success,
    Error,
}

pub const ATTR_USERNAME: u16 = 0x0006;
pub const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
pub const ATTR_ERROR_CODE: u16 = 0x0009;
pub const ATTR_CHANNEL_NUMBER: u16 = 0x000C;
pub const ATTR_LIFETIME: u16 = 0x000D;
pub const ATTR_XOR_PEER_ADDRESS: u16 = 0x0012;
pub const ATTR_DATA: u16 = 0x0013;
pub const ATTR_REALM: u16 = 0x0014;
pub const ATTR_NONCE: u16 = 0x0015;
pub const ATTR_XOR_RELAYED_ADDRESS: u16 = 0x0016;
pub const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;
pub const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
pub const ATTR_SOFTWARE: u16 = 0x8022;
pub const ATTR_FINGERPRINT: u16 = 0x8028;

/// XORed into the CRC-32 of a FINGERPRINT (RFC 5389 section 15.5).
const FINGERPRINT_XOR: u32 = 0x5354_554E;

/// The 14-bit message type for a method and class (RFC 5389 section 6).
pub fn encode_type(method: u16, class: Class) -> u16 {
    let c = match class {
        Class::Request => 0x000,
        Class::Indication => 0x010,
        Class::Success => 0x100,
        Class::Error => 0x110,
    };
    (method & 0x000F) | ((method & 0x0070) << 1) | ((method & 0x0F80) << 2) | c
}

pub fn decode_type(typ: u16) -> (u16, Class) {
    let method = (typ & 0x000F) | ((typ >> 1) & 0x0070) | ((typ >> 2) & 0x0F80);
    let class = match typ & 0x0110 {
        0x000 => Class::Request,
        0x010 => Class::Indication,
        0x100 => Class::Success,
        _ => Class::Error,
    };
    (method, class)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub typ: u16,
    pub tid: [u8; 12],
    pub attrs: Vec<(u16, Vec<u8>)>,
    /// Byte offset of a MESSAGE-INTEGRITY attribute's header, when present.
    pub integrity_at: Option<usize>,
}

impl Message {
    pub fn method(&self) -> u16 {
        decode_type(self.typ).0
    }
    pub fn class(&self) -> Class {
        decode_type(self.typ).1
    }
    pub fn attr(&self, kind: u16) -> Option<&[u8]> {
        self.attrs
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, v)| v.as_slice())
    }
    pub fn text(&self, kind: u16) -> Option<String> {
        self.attr(kind)
            .map(|v| String::from_utf8_lossy(v).into_owned())
    }
    pub fn xor_address(&self, kind: u16) -> Option<SocketAddr> {
        decode_xor_address(self.attr(kind)?, &self.tid)
    }

    /// Parse one datagram. `None` for anything that is not a STUN message.
    pub fn parse(d: &[u8]) -> Option<Message> {
        if d.len() < HEADER_LEN || d[0] & 0xC0 != 0 {
            return None;
        }
        let typ = u16::from_be_bytes([d[0], d[1]]);
        let len = u16::from_be_bytes([d[2], d[3]]) as usize;
        if u32::from_be_bytes([d[4], d[5], d[6], d[7]]) != MAGIC_COOKIE
            || !len.is_multiple_of(4)
            || d.len() < HEADER_LEN + len
        {
            return None;
        }
        let mut tid = [0u8; 12];
        tid.copy_from_slice(&d[8..20]);
        let mut attrs = Vec::new();
        let mut integrity_at = None;
        let mut at = HEADER_LEN;
        let end = HEADER_LEN + len;
        while at + 4 <= end {
            let kind = u16::from_be_bytes([d[at], d[at + 1]]);
            let alen = u16::from_be_bytes([d[at + 2], d[at + 3]]) as usize;
            if at + 4 + alen > end {
                return None;
            }
            if kind == ATTR_MESSAGE_INTEGRITY && integrity_at.is_none() {
                integrity_at = Some(at);
            }
            attrs.push((kind, d[at + 4..at + 4 + alen].to_vec()));
            at += 4 + alen.div_ceil(4) * 4;
        }
        Some(Message {
            typ,
            tid,
            attrs,
            integrity_at,
        })
    }
}

/// Whether `d`'s MESSAGE-INTEGRITY is the HMAC-SHA1 of the message up to it,
/// under `key`, with the header length counted as if the message ended right
/// after the attribute (RFC 5389 section 15.4).
pub fn integrity_ok(d: &[u8], at: usize, key: &[u8]) -> bool {
    if at + 24 > d.len() {
        return false;
    }
    let mut head = d[..at].to_vec();
    let len = (at + 24 - HEADER_LEN) as u16;
    head[2..4].copy_from_slice(&len.to_be_bytes());
    hmac_sha1(key, &head) == d[at + 4..at + 24]
}

/// Builds a message. Attribute values are padded to four bytes.
pub struct Builder {
    typ: u16,
    tid: [u8; 12],
    body: Vec<u8>,
}

impl Builder {
    pub fn new(method: u16, class: Class, tid: [u8; 12]) -> Self {
        Self {
            typ: encode_type(method, class),
            tid,
            body: Vec::new(),
        }
    }
    pub fn raw(mut self, kind: u16, value: &[u8]) -> Self {
        self.body.extend_from_slice(&kind.to_be_bytes());
        self.body
            .extend_from_slice(&(value.len() as u16).to_be_bytes());
        self.body.extend_from_slice(value);
        while !self.body.len().is_multiple_of(4) {
            self.body.push(0);
        }
        self
    }
    pub fn text(self, kind: u16, value: &str) -> Self {
        self.raw(kind, value.as_bytes())
    }
    pub fn u32(self, kind: u16, value: u32) -> Self {
        self.raw(kind, &value.to_be_bytes())
    }
    pub fn xor_address(self, kind: u16, a: SocketAddr) -> Self {
        let tid = self.tid;
        self.raw(kind, &encode_xor_address(a, &tid))
    }
    pub fn error(self, code: u16, reason: &str) -> Self {
        let mut v = vec![0, 0, (code / 100) as u8, (code % 100) as u8];
        v.extend_from_slice(reason.as_bytes());
        self.raw(ATTR_ERROR_CODE, &v)
    }
    fn header(&self, extra: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.body.len() + extra);
        out.extend_from_slice(&self.typ.to_be_bytes());
        out.extend_from_slice(&((self.body.len() + extra) as u16).to_be_bytes());
        out.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
        out.extend_from_slice(&self.tid);
        out
    }
    pub fn finish(self) -> Vec<u8> {
        let mut out = self.header(0);
        out.extend_from_slice(&self.body);
        out
    }
    /// With a MESSAGE-INTEGRITY computed under `key` as the last attribute.
    pub fn finish_with_integrity(self, key: &[u8]) -> Vec<u8> {
        let mut out = self.header(24);
        out.extend_from_slice(&self.body);
        let mac = hmac_sha1(key, &out);
        out.extend_from_slice(&ATTR_MESSAGE_INTEGRITY.to_be_bytes());
        out.extend_from_slice(&20u16.to_be_bytes());
        out.extend_from_slice(&mac);
        out
    }
}

/// CRC-32 as used by FINGERPRINT (ISO 3309, the same polynomial as zlib).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for b in data {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Append a FINGERPRINT to a finished message, counting it in the header's
/// length first, as the CRC covers the header with that length.
pub fn append_fingerprint(msg: &mut Vec<u8>) {
    if msg.len() < HEADER_LEN {
        return;
    }
    let len = (msg.len() + 8 - HEADER_LEN) as u16;
    msg[2..4].copy_from_slice(&len.to_be_bytes());
    let crc = crc32(msg) ^ FINGERPRINT_XOR;
    msg.extend_from_slice(&ATTR_FINGERPRINT.to_be_bytes());
    msg.extend_from_slice(&4u16.to_be_bytes());
    msg.extend_from_slice(&crc.to_be_bytes());
}

pub fn encode_xor_address(a: SocketAddr, tid: &[u8; 12]) -> Vec<u8> {
    let port = a.port() ^ (MAGIC_COOKIE >> 16) as u16;
    let mut out = vec![0, if a.is_ipv4() { 1 } else { 2 }];
    out.extend_from_slice(&port.to_be_bytes());
    match a.ip() {
        IpAddr::V4(ip) => out.extend_from_slice(&(u32::from(ip) ^ MAGIC_COOKIE).to_be_bytes()),
        IpAddr::V6(ip) => {
            let mut mask = [0u8; 16];
            mask[..4].copy_from_slice(&MAGIC_COOKIE.to_be_bytes());
            mask[4..].copy_from_slice(tid);
            let o = ip.octets();
            out.extend((0..16).map(|i| o[i] ^ mask[i]));
        }
    }
    out
}

pub fn decode_xor_address(v: &[u8], tid: &[u8; 12]) -> Option<SocketAddr> {
    let port = u16::from_be_bytes([*v.get(2)?, *v.get(3)?]) ^ (MAGIC_COOKIE >> 16) as u16;
    match *v.get(1)? {
        1 if v.len() >= 8 => {
            let x = u32::from_be_bytes([v[4], v[5], v[6], v[7]]) ^ MAGIC_COOKIE;
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(x)), port))
        }
        2 if v.len() >= 20 => {
            let mut mask = [0u8; 16];
            mask[..4].copy_from_slice(&MAGIC_COOKIE.to_be_bytes());
            mask[4..].copy_from_slice(tid);
            let mut o = [0u8; 16];
            for i in 0..16 {
                o[i] = v[4 + i] ^ mask[i];
            }
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(o)), port))
        }
        _ => None,
    }
}

/// The long-term credential key (RFC 5389 section 15.4).
pub fn long_term_key(username: &str, realm: &str, password: &str) -> [u8; 16] {
    let mut h = Md5::new();
    h.update(format!("{username}:{realm}:{password}").as_bytes());
    h.finalize().into()
}

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

pub fn hmac_sha1(key: &[u8], data: &[u8]) -> [u8; 20] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..20].copy_from_slice(&sha1(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    inner.extend_from_slice(data);
    let mut outer: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    outer.extend_from_slice(&sha1(&inner));
    sha1(&outer)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn message_types_match_the_rfc_values() {
        assert_eq!(encode_type(BINDING, Class::Request), 0x0001);
        assert_eq!(encode_type(BINDING, Class::Success), 0x0101);
        assert_eq!(encode_type(ALLOCATE, Class::Request), 0x0003);
        assert_eq!(encode_type(ALLOCATE, Class::Success), 0x0103);
        assert_eq!(encode_type(ALLOCATE, Class::Error), 0x0113);
        assert_eq!(encode_type(REFRESH, Class::Request), 0x0004);
        assert_eq!(encode_type(SEND, Class::Indication), 0x0016);
        assert_eq!(encode_type(DATA, Class::Indication), 0x0017);
        assert_eq!(encode_type(CREATE_PERMISSION, Class::Request), 0x0008);
        assert_eq!(encode_type(CHANNEL_BIND, Class::Request), 0x0009);
        for m in [
            BINDING,
            ALLOCATE,
            REFRESH,
            SEND,
            DATA,
            CREATE_PERMISSION,
            CHANNEL_BIND,
        ] {
            for c in [
                Class::Request,
                Class::Indication,
                Class::Success,
                Class::Error,
            ] {
                assert_eq!(decode_type(encode_type(m, c)), (m, c));
            }
        }
    }

    #[test]
    fn sha1_and_hmac_match_published_vectors() {
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        // RFC 2202 test case 1.
        assert_eq!(
            hex(&hmac_sha1(&[0x0b; 20], b"Hi There")),
            "b617318655057264e28bc0b6fb378c8ef146be00"
        );
        // RFC 2202 test case 6: a key longer than the block.
        assert_eq!(
            hex(&hmac_sha1(
                &[0xaa; 80],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "aa4ae5e15272d00e95705637ce8a3b55ed402112"
        );
    }

    #[test]
    fn xor_addresses_match_rfc_5769() {
        // RFC 5769 section 2.2: 192.0.2.1:32853.
        let a: SocketAddr = "192.0.2.1:32853".parse().unwrap();
        assert_eq!(
            encode_xor_address(a, &[0; 12]),
            [0x00, 0x01, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]
        );
        assert_eq!(
            decode_xor_address(&encode_xor_address(a, &[0; 12]), &[0; 12]),
            Some(a)
        );
        // RFC 5769 section 2.3: the IPv6 sample, with its transaction id.
        let tid = [
            0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae,
        ];
        let v6: SocketAddr = "[2001:db8:1234:5678:11:2233:4455:6677]:32853"
            .parse()
            .unwrap();
        assert_eq!(
            encode_xor_address(v6, &tid),
            [
                0x00, 0x02, 0xa1, 0x47, 0x01, 0x13, 0xa9, 0xfa, 0xa5, 0xd3, 0xf1, 0x79, 0xbc, 0x25,
                0xf4, 0xb5, 0xbe, 0xd2, 0xb9, 0xd9
            ]
        );
    }

    #[test]
    fn integrity_round_trips_and_detects_changes() {
        let key = long_term_key("user", "realm", "pass");
        let m = Builder::new(ALLOCATE, Class::Request, [7u8; 12])
            .text(ATTR_USERNAME, "user")
            .finish_with_integrity(&key);
        let parsed = Message::parse(&m).unwrap();
        let at = parsed.integrity_at.unwrap();
        assert!(integrity_ok(&m, at, &key));
        assert!(!integrity_ok(
            &m,
            at,
            &long_term_key("user", "realm", "other")
        ));
        let mut tampered = m.clone();
        tampered[HEADER_LEN + 5] ^= 1;
        assert!(!integrity_ok(&tampered, at, &key));
    }

    /// The first record a PES 2021 client sent on its TURN TLS stream
    /// (OBSERVED): Allocate with LIFETIME 60, REQUESTED-TRANSPORT UDP, an
    /// empty 0x8030, SOFTWARE `ktc-0.0.0` and a FINGERPRINT.
    pub(crate) const PES2021_ALLOCATE: [u8; 64] = [
        0x00, 0x03, 0x00, 0x2c, 0x21, 0x12, 0xa4, 0x42, 0xb5, 0xd8, 0xfa, 0xee, 0x79, 0x58, 0x16,
        0x47, 0x7f, 0xda, 0x34, 0x94, 0x00, 0x0d, 0x00, 0x04, 0x00, 0x00, 0x00, 0x3c, 0x00, 0x19,
        0x00, 0x04, 0x11, 0x00, 0x00, 0x00, 0x80, 0x30, 0x00, 0x00, 0x80, 0x22, 0x00, 0x09, 0x6b,
        0x74, 0x63, 0x2d, 0x30, 0x2e, 0x30, 0x2e, 0x30, 0x00, 0x00, 0x00, 0x80, 0x28, 0x00, 0x04,
        0x27, 0x98, 0x6f, 0x3d,
    ];

    #[test]
    fn fingerprint_matches_the_one_the_client_sent() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let mut m = PES2021_ALLOCATE[..56].to_vec();
        m[2..4].copy_from_slice(&36u16.to_be_bytes());
        append_fingerprint(&mut m);
        assert_eq!(m, PES2021_ALLOCATE);
        let parsed = Message::parse(&PES2021_ALLOCATE).unwrap();
        assert_eq!(parsed.method(), ALLOCATE);
        assert_eq!(parsed.attr(ATTR_LIFETIME), Some(&[0, 0, 0, 0x3c][..]));
        assert_eq!(
            parsed.attr(ATTR_REQUESTED_TRANSPORT).map(|v| v[0]),
            Some(17)
        );
        assert_eq!(parsed.attr(0x8030), Some(&[][..]));
        assert!(parsed.attr(ATTR_USERNAME).is_none());
    }

    #[test]
    fn a_non_stun_datagram_is_not_parsed() {
        assert!(Message::parse(&[0x40, 0, 0, 4, 1, 2, 3, 4]).is_none());
        assert!(Message::parse(&[0u8; 20]).is_none());
    }
}
