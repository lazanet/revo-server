//! Per-title framing parameters.
//!
//! Konami reused one framing scheme across this family for a long time: an 8-byte
//! big-endian header of `[u16 id | u16 len | u32 counter]` followed by a body, with
//! the whole packet obfuscated by a cyclic 4-byte XOR. What varies between titles
//! is the key and which integrity field, if any, sits between header and body.
//!
//! Making those two things configuration rather than constants is what lets one
//! codec serve several titles. See `docs/titles.md` for the evidence
//! behind each preset and how confident it is.

/// The integrity field a title places between header and body, if any.
///
/// Two schemes are attested in this family, which is why this is an enum rather
/// than a boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Digest {
    /// No digest. The header is followed directly by the body.
    None,
    /// Plain MD5 over `header || body`. PES5 and PES6.
    Md5,
    /// HMAC-MD5 keyed by `key`, over the header and the body as it appears on the
    /// wire.
    HmacMd5 { key: &'static [u8] },
}

#[allow(clippy::len_without_is_empty)] // length zero is spelled `is_none`, the only digest-less variant
impl Digest {
    pub const fn len(&self) -> usize {
        match self {
            Digest::None => 0,
            Digest::Md5 | Digest::HmacMd5 { .. } => crate::codec::DIGEST_LEN,
        }
    }

    pub const fn is_none(&self) -> bool {
        matches!(self, Digest::None)
    }
}

/// Framing parameters for one title or protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Framing {
    pub name: &'static str,
    /// Cyclic obfuscation key, restarting at index 0 for each packet.
    pub key: [u8; 4],
    /// Integrity field between header and body.
    pub digest: Digest,
    /// Whether to actually compute the outbound digest.
    ///
    /// When false the field is still written, at its full width, filled with
    /// zeros. That is not the same as [`Digest::None`], which removes the field
    /// and changes the frame layout; the client would not recognise that at all.
    ///
    /// **Inbound packets are verified either way.** This only governs what we
    /// send. The evidence for it being safe is that a deployed server has sent
    /// nothing but zeros here for years, so the PES6 client does not check the
    /// server's digest (inferred). Nothing establishes the reverse, and verifying what
    /// arrives is the only integrity check this protocol has.
    ///
    /// Off by default. A server that silently stops signing is a server whose
    /// operator cannot tell whether it is signing.
    pub sign_outbound: bool,
}

impl Framing {
    /// PES5, WE9, WE9LE, PES6 and WE2007.
    ///
    /// Verified against a recorded session's implementation and exercised by the
    /// phase 0 test suite.
    pub const PES6: Framing = Framing {
        name: "pes6",
        key: [0xa6, 0x77, 0x95, 0x7c],
        digest: Digest::Md5,
        sign_outbound: true,
    };

    /// Metal Gear Online 2, PS3, 2008. Not a PES title.
    ///
    /// Included because it is the strongest evidence that this framing is a Konami
    /// family rather than a PES quirk: an independently reverse-engineered title on
    /// a different platform, two years after PES6, with a byte-identical header
    /// layout and the same whole-packet cyclic XOR. It differs only in using a
    /// keyed digest. See `docs/titles.md`.
    ///
    /// Inferred: both the key and the HMAC key are constants recovered from the
    /// client.
    pub const MGO2: Framing = Framing {
        name: "mgo2",
        key: [0x5a, 0x70, 0x85, 0xaf],
        digest: Digest::HmacMd5 {
            key: b"Z7/biJ46TzGF-8yx",
        },
        sign_outbound: true,
    };

    /// PES 2010, 2011, 2012 and 2013 on PC.
    ///
    /// **Verified** against a real captured frame from a recorded session, whose
    /// MD5 validates under exactly these parameters. The header layout is identical
    /// to [`Framing::PES6`]; only the obfuscation key differs.
    ///
    /// The payload inside this frame is separately Blowfish-encrypted, which is a
    /// concern for the title profile rather than the codec.
    pub const PES2013: Framing = Framing {
        name: "pes2013",
        key: [0x5b, 0x9f, 0x2e, 0x64],
        digest: Digest::Md5,
        sign_outbound: true,
    };

    /// Konami ConnectGate "NclMio", used by the PES 2021 generation.
    ///
    /// **Unverified**, but on much firmer ground than it was. Public PES 2021
    /// research uses the same obfuscation key as [`Framing::PES2013`], and the
    /// opcodes that research reports resolve, under that key, to packet ids in the
    /// same range as the verified PES 2013 gate traffic.
    ///
    /// So this is set to the PES 2013 parameters rather than to what one early
    /// source reported. That source described an 8-byte header with no digest; a
    /// verified PES 2013 frame has a 16-byte digest at offset 8, so that source had
    /// most likely mistaken the digest for the first 16 bytes of the payload.
    /// Confirm against a capture before relying on it.
    ///
    /// **A reason for less confidence, not more.** Static analysis of the real
    /// binary, done by an independent community reverse-engineering effort,
    /// found this exact key exactly once in the whole 432 MB executable, outside the crypto code and
    /// never used as an immediate, alongside a described two-phase
    /// key-exchange scheme that negotiates a session key at connect time. A
    /// negotiated key would never appear as a literal, which is consistent
    /// with what was found. This does not mean the key is wrong for whatever
    /// session the public research captured; it means it may be a
    /// session-derived or fallback value rather than a fixed constant, and a
    /// server that only ever offers this one key and this one cipher has no
    /// path forward the moment a real client negotiates anything else.
    /// Unconfirmed either way; recorded so the next change here starts from
    /// the stronger doubt, not the older, weaker one.
    ///
    /// **What the lineage question now looks like.** A public forum thread
    /// reports the first application payload a real client sends as
    /// `CMD_GET_SVRLIST`, with `msgid`, `rqid`
    /// and `svrtype` fields - the key-value era's own command, which is what
    /// this constant assumes. The same source describes the transport as XOR,
    /// then Blowfish, then MD5, then **MessagePack**, where PES 2010-2013
    /// carry text key-value bodies. If that holds, the frame modelled here is
    /// right about the envelope and the layer above it is not text. Claimed,
    /// not captured; nothing here changes on the strength of it.
    pub const PES2021: Framing = Framing {
        name: "pes2021",
        key: [0x5b, 0x9f, 0x2e, 0x64],
        digest: Digest::Md5,
        sign_outbound: true,
    };

    /// The same framing with outbound signing turned off.
    ///
    /// The field stays, zero-filled. See [`Framing::sign_outbound`].
    pub const fn unsigned(mut self) -> Self {
        self.sign_outbound = false;
        self
    }

    /// Bytes preceding the body.
    pub const fn prefix_len(&self) -> usize {
        crate::codec::HEADER_LEN + self.digest.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_length_follows_digest_presence() {
        assert_eq!(Framing::PES6.prefix_len(), 24);
        assert_eq!(Framing::MGO2.prefix_len(), 24);
        assert_eq!(Framing::PES2013.prefix_len(), 24);
    }

    /// Three titles across fifteen years agree on the header layout. Only the key
    /// and the digest scheme vary.
    #[test]
    fn the_family_shares_one_header_layout() {
        for f in [
            Framing::PES6,
            Framing::MGO2,
            Framing::PES2013,
            Framing::PES2021,
        ] {
            assert_eq!(
                f.prefix_len(),
                24,
                "{} diverges from the family layout",
                f.name
            );
        }
    }

    /// Every preset puts the body at a 4-byte-aligned offset, which is what makes
    /// the obfuscated body shareable across recipients of a broadcast.
    #[test]
    fn body_offset_is_key_aligned_for_every_preset() {
        for f in [Framing::PES6, Framing::MGO2, Framing::PES2013] {
            assert_eq!(f.prefix_len() % 4, 0, "{} body is not key-aligned", f.name);
        }
    }

    /// The two attested titles agree on the header layout, differing only in how
    /// the digest is computed.
    #[test]
    fn attested_titles_share_a_header_layout() {
        assert_eq!(Framing::PES6.prefix_len(), Framing::MGO2.prefix_len());
        assert_ne!(Framing::PES6.key, Framing::MGO2.key);
        assert_ne!(Framing::PES6.digest, Framing::MGO2.digest);
    }
}
