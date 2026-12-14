//! STUN message encoding, enough for a binding responder and no more.
//!
//! ```text
//! 0                   1                   2                   3
//! |0 0|     type      |         length        |
//! |             magic cookie (RFC 5389 only)  |
//! |             transaction id (96 or 128 bits)|
//! |             attributes...                 |
//! ```
//!
//! The first two bits are zero, which is what lets a server share a port between
//! STUN and another protocol. Nothing here relies on that, but it is why a
//! malformed check on those bits is worth doing rather than ignoring.

/// The value RFC 5389 puts at offset 4. Absent in RFC 3489.
pub const MAGIC_COOKIE: u32 = 0x2112_A442;

/// Every STUN message starts with this many bytes.
pub const HEADER_LEN: usize = 20;

/// The only method this answers.
pub const BINDING: u16 = 0x0001;

/// `MAPPED-ADDRESS`, RFC 3489 and still valid in 5389.
pub const ATTR_MAPPED_ADDRESS: u16 = 0x0001;
/// `XOR-MAPPED-ADDRESS`, RFC 5389.
pub const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
/// `SOFTWARE`, RFC 5389. Purely informational.
pub const ATTR_SOFTWARE: u16 = 0x8022;

/// `CHANGE-REQUEST`, RFC 3489. Two flags asking the server to answer from a
/// different address, a different port, or both.
pub const ATTR_CHANGE_REQUEST: u16 = 0x0003;
/// `SOURCE-ADDRESS`, RFC 3489. Where this response was sent from.
pub const ATTR_SOURCE_ADDRESS: u16 = 0x0004;
/// `CHANGED-ADDRESS`, RFC 3489. The address a `CHANGE-REQUEST` would answer from.
pub const ATTR_CHANGED_ADDRESS: u16 = 0x0005;
/// `RESPONSE-ORIGIN`, RFC 5780. The modern spelling of `SOURCE-ADDRESS`.
pub const ATTR_RESPONSE_ORIGIN: u16 = 0x802B;
/// `OTHER-ADDRESS`, RFC 5780. The modern spelling of `CHANGED-ADDRESS`.
///
/// This is the attribute a NAT-behaviour probe needs before it can begin. RFC
/// 5780's mapping tests do not use `CHANGE-REQUEST`: test I learns the
/// alternate address from here, and tests II and III send their next requests
/// straight to it. A server that omits it leaves a client with nowhere to send
/// test II, and the probe stops after one exchange.
pub const ATTR_OTHER_ADDRESS: u16 = 0x802C;

/// `CHANGE-REQUEST` bit asking for a different source address.
pub const CHANGE_IP: u8 = 0x04;
/// `CHANGE-REQUEST` bit asking for a different source port.
pub const CHANGE_PORT: u8 = 0x02;

/// Address family codes used inside an address attribute.
const FAMILY_IPV4: u8 = 0x01;
const FAMILY_IPV6: u8 = 0x02;

/// What a message is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Binding,
    Other(u16),
}

/// Request, response or error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Request,
    Indication,
    SuccessResponse,
    ErrorResponse,
}

/// The id a client matches a response to its request by.
///
/// Twelve bytes under RFC 5389. Under RFC 3489 the whole sixteen bytes from
/// offset 4 are the id, so the cookie's four bytes are part of it; carrying
/// sixteen and remembering whether the first four were a cookie is what lets one
/// responder answer both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransactionId {
    bytes: [u8; 16],
    /// Whether the first four bytes were the RFC 5389 cookie.
    modern: bool,
}

impl TransactionId {
    pub fn is_modern(&self) -> bool {
        self.modern
    }

    /// The whole sixteen bytes as they appeared on the wire.
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.bytes
    }
}

/// A parsed binding request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingRequest {
    pub transaction: TransactionId,
    /// What the request's `CHANGE-REQUEST` asked for, if it carried one.
    pub change: ChangeRequest,
}

/// Which of the server's addresses a request asked to be answered from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChangeRequest {
    pub ip: bool,
    pub port: bool,
}

impl ChangeRequest {
    pub fn asked_for_anything(self) -> bool {
        self.ip || self.port
    }
}

/// Read the `CHANGE-REQUEST` flags out of a request, if it carries the attribute.
fn change_request(datagram: &[u8]) -> ChangeRequest {
    for attribute in attributes(datagram) {
        if attribute.kind == ATTR_CHANGE_REQUEST && attribute.value.len() == 4 {
            let flags = attribute.value[3];
            return ChangeRequest {
                ip: flags & CHANGE_IP != 0,
                port: flags & CHANGE_PORT != 0,
            };
        }
    }
    ChangeRequest::default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("message is {0} bytes, shorter than a STUN header")]
    TooShort(usize),
    #[error("first two bits are not zero, so this is not STUN")]
    NotStun,
    #[error("declared attribute length {declared} does not fit in {available} bytes")]
    LengthMismatch { declared: usize, available: usize },
    #[error("method {0:#06x} is not binding")]
    NotBinding(u16),
    #[error("not a request")]
    NotARequest,
}

/// Read the class and method out of a message type.
///
/// The bits are interleaved, which is the one genuinely awkward thing about this
/// format: the class is two bits at positions 4 and 8 of the type field.
fn split_type(message_type: u16) -> (Class, u16) {
    let class = ((message_type & 0x0100) >> 7) | ((message_type & 0x0010) >> 4);
    let method =
        (message_type & 0x000f) | ((message_type & 0x00e0) >> 1) | ((message_type & 0x3e00) >> 2);
    let class = match class {
        0b00 => Class::Request,
        0b01 => Class::Indication,
        0b10 => Class::SuccessResponse,
        _ => Class::ErrorResponse,
    };
    (class, method)
}

/// The inverse of [`split_type`].
fn join_type(class: Class, method: u16) -> u16 {
    let c = match class {
        Class::Request => 0b00,
        Class::Indication => 0b01,
        Class::SuccessResponse => 0b10,
        Class::ErrorResponse => 0b11,
    };
    (method & 0x000f)
        | ((method & 0x0070) << 1)
        | ((method & 0x0f80) << 2)
        | ((c & 0b01) << 4)
        | ((c & 0b10) << 7)
}

impl BindingRequest {
    /// Parse a datagram.
    pub fn parse(datagram: &[u8]) -> Result<Self, ParseError> {
        if datagram.len() < HEADER_LEN {
            return Err(ParseError::TooShort(datagram.len()));
        }
        if datagram[0] & 0xc0 != 0 {
            return Err(ParseError::NotStun);
        }
        let message_type = u16::from_be_bytes([datagram[0], datagram[1]]);
        let declared = u16::from_be_bytes([datagram[2], datagram[3]]) as usize;
        let available = datagram.len() - HEADER_LEN;
        if declared > available {
            return Err(ParseError::LengthMismatch {
                declared,
                available,
            });
        }

        let (class, method) = split_type(message_type);
        if method != BINDING {
            return Err(ParseError::NotBinding(method));
        }
        if class != Class::Request {
            return Err(ParseError::NotARequest);
        }

        let cookie = u32::from_be_bytes([datagram[4], datagram[5], datagram[6], datagram[7]]);
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&datagram[4..20]);
        Ok(Self {
            transaction: TransactionId {
                bytes,
                modern: cookie == MAGIC_COOKIE,
            },
            change: change_request(datagram),
        })
    }
}

/// One attribute, for reading a response back in a test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub kind: u16,
    pub value: Vec<u8>,
}

/// Build a success response reporting where the request came from.
///
/// Always carries `MAPPED-ADDRESS`, and adds `XOR-MAPPED-ADDRESS` when the
/// request used RFC 5389. See the crate docs for why both.
///
/// `software`, when given, is sent as a `SOFTWARE` attribute. It is
/// informational and a deployment that would rather not announce itself passes
/// `None`.
pub fn binding_response(
    request: &BindingRequest,
    from: std::net::SocketAddr,
    software: Option<&str>,
) -> Vec<u8> {
    binding_response_echoing(request, from, software, &[])
}

/// Attribute types a PES client sends that this server does not understand.
///
/// **Observed** from PES 2017, which sends two binding requests: one carrying
/// `0xf000`, and one carrying `0x9090` and `0x9091`. A contributor on a public forum
/// reports the same `0x9090` and `0x9091`, at the same lengths, from PES 2018
/// and PES 2021, so they belong to Konami's NTL library rather than to any one
/// title.
///
/// Nothing here knows what they mean.
pub const KONAMI_VENDOR_ATTRIBUTES: &[u16] = &[0x9090, 0x9091, 0xf000];

/// A binding response that also echoes chosen attributes from the request.
///
/// Echoing is not STUN: a binding response carries the server's view of the
/// client, not the client's own words back. It exists because Konami's clients
/// send vendor attributes whose purpose is unknown, and returning them is the
/// cheapest way to find out whether the client requires them. A deployment that
/// passes an empty list gets a plain RFC response.
pub fn binding_response_echoing(
    request: &BindingRequest,
    from: std::net::SocketAddr,
    software: Option<&str>,
    echo: &[Attribute],
) -> Vec<u8> {
    binding_response_full(request, from, software, echo, None, None)
}

/// A binding response that also tells the client where else this server listens.
///
/// `origin` is the address this response leaves from and `other` the address a
/// NAT-behaviour probe should send its next request to. Both are optional
/// because a deployment running a single socket has no honest value for
/// `other`, and announcing one it does not listen on is worse than announcing
/// nothing: the client would send test II into a void and wait out its timeout.
///
/// Both spellings of each go out. RFC 3489's `SOURCE-ADDRESS` and
/// `CHANGED-ADDRESS` and RFC 5780's `RESPONSE-ORIGIN` and `OTHER-ADDRESS` carry
/// the same values, and which one a given client reads is not knowable from the
/// request, since `CHANGE-REQUEST` is legal in both.
///
/// An unspecified address (`0.0.0.0` or `::`) in either is left out. It is what
/// a socket bound to the wildcard reports as its own address, and a client told
/// the response came from `0.0.0.0` has been told nothing true.
pub fn binding_response_full(
    request: &BindingRequest,
    from: std::net::SocketAddr,
    software: Option<&str>,
    echo: &[Attribute],
    origin: Option<std::net::SocketAddr>,
    other: Option<std::net::SocketAddr>,
) -> Vec<u8> {
    // One buffer for the whole message, header first with its length patched
    // in at the end, and each address encoded on the stack: a response costs
    // a single allocation.
    let mut out = Vec::with_capacity(HEADER_LEN + 128);
    out.extend_from_slice(&join_type(Class::SuccessResponse, BINDING).to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    // Echoed whole, so an RFC 3489 client gets its sixteen bytes back and an RFC
    // 5389 client gets the cookie followed by its twelve.
    out.extend_from_slice(request.transaction.as_bytes());
    for attribute in echo {
        push_attribute(&mut out, attribute.kind, &attribute.value);
    }
    let (bytes, n) = address_bytes(from);
    push_attribute(&mut out, ATTR_MAPPED_ADDRESS, &bytes[..n]);
    if request.transaction.modern {
        let (bytes, n) = xor_address_bytes(from, &request.transaction);
        push_attribute(&mut out, ATTR_XOR_MAPPED_ADDRESS, &bytes[..n]);
    }
    let origin = origin.filter(|a| !a.ip().is_unspecified());
    let other = other.filter(|a| !a.ip().is_unspecified());
    if let Some(origin) = origin {
        let (bytes, n) = address_bytes(origin);
        push_attribute(&mut out, ATTR_SOURCE_ADDRESS, &bytes[..n]);
        push_attribute(&mut out, ATTR_RESPONSE_ORIGIN, &bytes[..n]);
    }
    if let Some(other) = other {
        let (bytes, n) = address_bytes(other);
        push_attribute(&mut out, ATTR_CHANGED_ADDRESS, &bytes[..n]);
        push_attribute(&mut out, ATTR_OTHER_ADDRESS, &bytes[..n]);
    }
    if let Some(software) = software {
        // Padded with spaces to a four-byte multiple. The binding-response
        // decoder in PES 2011's network library (mrd_upnp_stun.c, READ at
        // 0x8c7d20) ends its attribute loop when the sum of `4 + length` equals
        // the header's length, which counts padding, so an attribute whose own
        // length is not a multiple of four never ends the loop and the decoder
        // reads off the end of its stack buffer (OBSERVED: the client exited
        // during "Testing Network Environment" with `pes-server`, ten bytes).
        let padded = software.len().div_ceil(4) * 4;
        out.extend_from_slice(&ATTR_SOFTWARE.to_be_bytes());
        out.extend_from_slice(&(padded as u16).to_be_bytes());
        out.extend_from_slice(software.as_bytes());
        out.resize(out.len() + (padded - software.len()), b' ');
    }
    let attributes = out.len() - HEADER_LEN;
    out[2..4].copy_from_slice(&(attributes as u16).to_be_bytes());
    out
}

/// Append one attribute, padded to a four-byte boundary.
///
/// The padding is not counted in the attribute's own length, which is the other
/// thing in this format that is easy to get wrong.
fn push_attribute(out: &mut Vec<u8>, kind: u16, value: &[u8]) {
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&(value.len() as u16).to_be_bytes());
    out.extend_from_slice(value);
    let padding = (4 - value.len() % 4) % 4;
    out.extend(std::iter::repeat_n(0u8, padding));
}

/// A MAPPED-ADDRESS value and its length, on the stack.
fn address_bytes(addr: std::net::SocketAddr) -> ([u8; 20], usize) {
    let mut out = [0u8; 20];
    out[1] = match addr.ip() {
        std::net::IpAddr::V4(_) => FAMILY_IPV4,
        std::net::IpAddr::V6(_) => FAMILY_IPV6,
    };
    out[2..4].copy_from_slice(&addr.port().to_be_bytes());
    match addr.ip() {
        std::net::IpAddr::V4(ip) => {
            out[4..8].copy_from_slice(&ip.octets());
            (out, 8)
        }
        std::net::IpAddr::V6(ip) => {
            out[4..20].copy_from_slice(&ip.octets());
            (out, 20)
        }
    }
}

#[cfg(test)]
fn mapped_address(addr: std::net::SocketAddr) -> Vec<u8> {
    let (bytes, n) = address_bytes(addr);
    bytes[..n].to_vec()
}

/// The same address, obscured so a NAT rewriting payloads cannot find it.
///
/// The port is XORed with the cookie's top half and the address with the cookie,
/// extended by the transaction id for IPv6.
fn xor_address_bytes(addr: std::net::SocketAddr, transaction: &TransactionId) -> ([u8; 20], usize) {
    let cookie = MAGIC_COOKIE.to_be_bytes();
    let (mut out, n) = address_bytes(addr);
    let port = addr.port() ^ ((MAGIC_COOKIE >> 16) as u16);
    out[2..4].copy_from_slice(&port.to_be_bytes());
    match addr.ip() {
        std::net::IpAddr::V4(_) => {
            for (o, c) in out[4..8].iter_mut().zip(cookie) {
                *o ^= c;
            }
        }
        std::net::IpAddr::V6(_) => {
            // Cookie then transaction id: the first four bytes of the stored id
            // are the cookie for a modern request, so the whole sixteen are
            // exactly the mask this needs.
            for (o, t) in out[4..20].iter_mut().zip(transaction.as_bytes()) {
                *o ^= t;
            }
        }
    }
    (out, n)
}

/// Read the attributes out of a message, for tests and for diagnostics.
pub fn attributes(message: &[u8]) -> Vec<Attribute> {
    let mut out = Vec::new();
    let mut at = HEADER_LEN;
    while at + 4 <= message.len() {
        let kind = u16::from_be_bytes([message[at], message[at + 1]]);
        let len = u16::from_be_bytes([message[at + 2], message[at + 3]]) as usize;
        let start = at + 4;
        if start + len > message.len() {
            break;
        }
        out.push(Attribute {
            kind,
            value: message[start..start + len].to_vec(),
        });
        at = start + len + (4 - len % 4) % 4;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    /// An RFC 5389 binding request, as any modern client sends one.
    fn modern_request() -> Vec<u8> {
        let mut out = vec![0x00, 0x01, 0x00, 0x00];
        out.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
        out.extend_from_slice(&[0xa1; 12]);
        out
    }

    /// An RFC 3489 request: no cookie, sixteen bytes of transaction id.
    fn legacy_request() -> Vec<u8> {
        let mut out = vec![0x00, 0x01, 0x00, 0x00];
        out.extend_from_slice(&[0xb2; 16]);
        out
    }

    fn addr() -> SocketAddr {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 5)), 5730)
    }

    #[test]
    fn the_class_and_method_bits_round_trip() {
        for class in [
            Class::Request,
            Class::Indication,
            Class::SuccessResponse,
            Class::ErrorResponse,
        ] {
            let joined = join_type(class, BINDING);
            assert_eq!(split_type(joined), (class, BINDING), "{class:?}");
        }
        // The two values the wire actually carries, spelled out.
        assert_eq!(join_type(Class::Request, BINDING), 0x0001);
        assert_eq!(join_type(Class::SuccessResponse, BINDING), 0x0101);
    }

    #[test]
    fn a_modern_request_parses_and_is_recognised_as_modern() {
        let request = BindingRequest::parse(&modern_request()).unwrap();
        assert!(request.transaction.is_modern());
    }

    /// The titles this project exists for are older than RFC 5389, so this is
    /// not a compatibility nicety.
    #[test]
    fn a_legacy_request_parses_and_is_recognised_as_legacy() {
        let request = BindingRequest::parse(&legacy_request()).unwrap();
        assert!(!request.transaction.is_modern());
        assert_eq!(request.transaction.as_bytes(), &[0xb2; 16]);
    }

    #[test]
    fn a_modern_client_gets_both_address_attributes() {
        let request = BindingRequest::parse(&modern_request()).unwrap();
        let response = binding_response(&request, addr(), None);
        let kinds: Vec<u16> = attributes(&response).iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [ATTR_MAPPED_ADDRESS, ATTR_XOR_MAPPED_ADDRESS]);
    }

    /// A client that predates the XOR attribute has no idea what it is, so
    /// sending one would be noise at best.
    #[test]
    fn a_legacy_client_gets_only_the_attribute_it_knows() {
        let request = BindingRequest::parse(&legacy_request()).unwrap();
        let response = binding_response(&request, addr(), None);
        let kinds: Vec<u16> = attributes(&response).iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [ATTR_MAPPED_ADDRESS]);
    }

    #[test]
    fn the_mapped_address_carries_the_address_the_request_came_from() {
        let request = BindingRequest::parse(&legacy_request()).unwrap();
        let response = binding_response(&request, addr(), None);
        let mapped = &attributes(&response)[0].value;
        assert_eq!(mapped[0], 0, "leading byte is reserved and zero");
        assert_eq!(mapped[1], FAMILY_IPV4);
        assert_eq!(u16::from_be_bytes([mapped[2], mapped[3]]), 5730);
        assert_eq!(&mapped[4..8], &[203, 0, 113, 5]);
    }

    /// The XOR attribute exists because some NATs rewrite anything in a payload
    /// that looks like an address, so undoing it must give the address back.
    #[test]
    fn the_xor_mapped_address_decodes_to_the_same_address() {
        let request = BindingRequest::parse(&modern_request()).unwrap();
        let response = binding_response(&request, addr(), None);
        let xor = &attributes(&response)[1].value;
        let port = u16::from_be_bytes([xor[2], xor[3]]) ^ ((MAGIC_COOKIE >> 16) as u16);
        assert_eq!(port, 5730);
        let cookie = MAGIC_COOKIE.to_be_bytes();
        let ip: Vec<u8> = xor[4..8]
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ cookie[i])
            .collect();
        assert_eq!(ip, [203, 0, 113, 5]);
        // And it must actually differ on the wire, or it is doing nothing.
        assert_ne!(&xor[4..8], &[203, 0, 113, 5]);
    }

    #[test]
    fn a_response_echoes_the_transaction_id_the_client_matches_on() {
        for raw in [modern_request(), legacy_request()] {
            let request = BindingRequest::parse(&raw).unwrap();
            let response = binding_response(&request, addr(), None);
            assert_eq!(
                &response[4..20],
                &raw[4..20],
                "the client matches on these bytes"
            );
        }
    }

    #[test]
    fn a_response_declares_the_length_of_what_follows_the_header() {
        let request = BindingRequest::parse(&modern_request()).unwrap();
        let response = binding_response(&request, addr(), Some("pes"));
        let declared = u16::from_be_bytes([response[2], response[3]]) as usize;
        assert_eq!(declared, response.len() - HEADER_LEN);
    }

    /// A decoder that sums `4 + length` per attribute and compares it with the
    /// header's length (PES 2011's) only agrees when every attribute's own
    /// length is a multiple of four, so the software string is padded with
    /// spaces and no attribute needs padding bytes.
    #[test]
    fn every_attribute_length_is_a_multiple_of_four() {
        let request = BindingRequest::parse(&modern_request()).unwrap();
        // Five bytes, which would need three of padding.
        let response = binding_response(&request, addr(), Some("rusty"));
        let software = attributes(&response)
            .into_iter()
            .find(|a| a.kind == ATTR_SOFTWARE)
            .unwrap();
        assert_eq!(software.value, b"rusty   ");
        let sum: usize = attributes(&response)
            .iter()
            .map(|a| 4 + a.value.len())
            .sum();
        assert_eq!(sum, response.len() - HEADER_LEN);
        assert_eq!(
            u16::from_be_bytes([response[2], response[3]]) as usize % 4,
            0
        );
    }

    #[test]
    fn things_that_are_not_binding_requests_are_named_rather_than_answered() {
        assert_eq!(
            BindingRequest::parse(&[0u8; 4]),
            Err(ParseError::TooShort(4))
        );
        // First two bits set: not STUN at all, which is what lets a port be shared.
        let mut not_stun = modern_request();
        not_stun[0] = 0xff;
        assert_eq!(BindingRequest::parse(&not_stun), Err(ParseError::NotStun));
        // A success response arriving at a server is not a request.
        let mut response = modern_request();
        response[0..2].copy_from_slice(&join_type(Class::SuccessResponse, BINDING).to_be_bytes());
        assert_eq!(
            BindingRequest::parse(&response),
            Err(ParseError::NotARequest)
        );
        // A length longer than the datagram.
        let mut lying = modern_request();
        lying[2..4].copy_from_slice(&64u16.to_be_bytes());
        assert!(matches!(
            BindingRequest::parse(&lying),
            Err(ParseError::LengthMismatch {
                declared: 64,
                available: 0
            }),
        ));
    }
}

#[cfg(test)]
mod echo_tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    /// Echoing is off by default, because a binding response carries the
    /// server's view of the client and not the client's own words back.
    #[test]
    fn a_plain_response_echoes_nothing() {
        let mut datagram = vec![0x00, 0x01, 0x00, 0x0c];
        datagram.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
        datagram.extend_from_slice(&[0xa1; 12]);
        datagram.extend_from_slice(&[0x90, 0x90, 0x00, 0x08]);
        datagram.extend_from_slice(&[0u8; 8]);

        let request = BindingRequest::parse(&datagram).expect("a binding request");
        let from = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), 1234);
        let plain = binding_response(&request, from, None);
        assert!(attributes(&plain).iter().all(|a| a.kind != 0x9090));

        let echoed = attributes(&datagram);
        let with = binding_response_echoing(&request, from, None, &echoed);
        assert!(
            attributes(&with)
                .iter()
                .any(|a| a.kind == 0x9090 && a.value.len() == 8),
            "the vendor attribute should come back unchanged",
        );
    }
}

#[cfg(test)]
mod discovery_tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    fn request_with(change: Option<u8>) -> Vec<u8> {
        let body: usize = if change.is_some() { 8 } else { 0 };
        let mut out = vec![0x00, 0x01];
        out.extend_from_slice(&(body as u16).to_be_bytes());
        out.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
        out.extend_from_slice(&[0xa1; 12]);
        if let Some(flags) = change {
            out.extend_from_slice(&[0x00, 0x03, 0x00, 0x04]);
            out.extend_from_slice(&[0x00, 0x00, 0x00, flags]);
        }
        out
    }

    fn addr(last: u8, port: u16) -> SocketAddr {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, last)), port)
    }

    /// Without an alternate the response says nothing about one, because a
    /// client told to probe an address this server does not answer on waits out
    /// a timeout instead of skipping the test.
    #[test]
    fn no_alternate_means_no_other_address() {
        let datagram = request_with(None);
        let request = BindingRequest::parse(&datagram).expect("a binding request");
        let response = binding_response(&request, addr(5, 1234), None);
        let kinds: Vec<u16> = attributes(&response).iter().map(|a| a.kind).collect();
        assert!(!kinds.contains(&ATTR_OTHER_ADDRESS));
        assert!(!kinds.contains(&ATTR_CHANGED_ADDRESS));
    }

    /// Both spellings go out together. Which one a client reads is not knowable
    /// from the request, since `CHANGE-REQUEST` is legal under both RFCs.
    #[test]
    fn an_alternate_is_announced_in_both_spellings() {
        let datagram = request_with(None);
        let request = BindingRequest::parse(&datagram).expect("a binding request");
        let response = binding_response_full(
            &request,
            addr(5, 1234),
            None,
            &[],
            Some(addr(10, 3478)),
            Some(addr(11, 3479)),
        );
        let found = attributes(&response);
        let value_of = |kind: u16| {
            found
                .iter()
                .find(|a| a.kind == kind)
                .map(|a| a.value.clone())
        };
        let alternate = mapped_address(addr(11, 3479));
        assert_eq!(
            value_of(ATTR_OTHER_ADDRESS).as_deref(),
            Some(&alternate[..])
        );
        assert_eq!(
            value_of(ATTR_CHANGED_ADDRESS).as_deref(),
            Some(&alternate[..])
        );
        let origin = mapped_address(addr(10, 3478));
        assert_eq!(value_of(ATTR_RESPONSE_ORIGIN).as_deref(), Some(&origin[..]));
        assert_eq!(value_of(ATTR_SOURCE_ADDRESS).as_deref(), Some(&origin[..]));
    }

    #[test]
    fn a_wildcard_address_is_never_announced() {
        let datagram = request_with(None);
        let request = BindingRequest::parse(&datagram).expect("a binding request");
        let wildcard = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 3478);
        let response = binding_response_full(
            &request,
            addr(5, 1234),
            None,
            &[],
            Some(wildcard),
            Some(wildcard),
        );
        let kinds: Vec<u16> = attributes(&response).iter().map(|a| a.kind).collect();
        for kind in [
            ATTR_SOURCE_ADDRESS,
            ATTR_RESPONSE_ORIGIN,
            ATTR_CHANGED_ADDRESS,
            ATTR_OTHER_ADDRESS,
        ] {
            assert!(
                !kinds.contains(&kind),
                "attribute {kind:#06x} named 0.0.0.0"
            );
        }
        assert!(
            kinds.contains(&ATTR_MAPPED_ADDRESS),
            "the client's own address still goes out"
        );
    }

    #[test]
    fn change_request_flags_are_read() {
        let none = BindingRequest::parse(&request_with(None)).expect("a request");
        assert!(!none.change.asked_for_anything());

        let port = BindingRequest::parse(&request_with(Some(CHANGE_PORT))).expect("a request");
        assert!(port.change.port && !port.change.ip);

        let both =
            BindingRequest::parse(&request_with(Some(CHANGE_IP | CHANGE_PORT))).expect("a request");
        assert!(both.change.port && both.change.ip);
    }
}
