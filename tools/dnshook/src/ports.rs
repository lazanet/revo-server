//! Port remapping: a program dials one port of a server and reaches another.
//!
//! Games hard-code the ports of their first server, and several share numbers,
//! so one host serving several of them would need each on its own address. An
//! entry's `ports` moves them on the client side instead, and the server binds
//! whatever the config says.
//!
//! A move applies only to connections toward that entry's server: the address
//! its `to` names, any address listed among its hosts, and whatever a hostname
//! `to` resolves to. Anything else, peers in a match included, is left alone,
//! because their ports are negotiated and a remap there would break
//! peer-to-peer play in a way that looks like a game bug.
//!
//! Replies are mapped back, so a datagram from the moved port is reported as
//! coming from the port the program sent to. A client that checks the source
//! of a reply against where it sent the request would otherwise drop it.
//!
//! This part is portable and tested on the build host; the socket hooks are in
//! `ports_hooks.rs`.

use std::collections::BTreeMap;

/// One entry's moves, as `(dialled, reached)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortMap {
    moves: Vec<(u16, u16)>,
}

impl PortMap {
    /// Read `{ 10881 = 20881, ... }`. TOML keys are strings, so the dialled
    /// port arrives as one.
    pub fn parse(raw: &BTreeMap<String, u16>) -> Result<Self, String> {
        let mut moves: Vec<(u16, u16)> = Vec::new();
        for (from, to) in raw {
            let from: u16 = from
                .parse()
                .ok()
                .filter(|p| *p != 0)
                .ok_or_else(|| format!("`{from}` in `ports` is not a port number"))?;
            if *to == 0 {
                return Err(format!(
                    "port {from} is moved to 0, which is not a destination"
                ));
            }
            if from == *to {
                return Err(format!("port {from} is moved to itself"));
            }
            // Two onto one make replies ambiguous: the source port would no
            // longer say which the program had dialled.
            if let Some((other, _)) = moves.iter().find(|(_, t)| t == to) {
                return Err(format!("ports {other} and {from} are both moved to {to}"));
            }
            moves.push((from, *to));
        }
        Ok(PortMap { moves })
    }

    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    /// The port to use in place of `port`, if it is moved.
    pub fn outbound(&self, port: u16) -> Option<u16> {
        self.moves
            .iter()
            .find(|(from, _)| *from == port)
            .map(|(_, to)| *to)
    }

    /// The port a reply from the moved `port` should appear to come from.
    pub fn inbound(&self, port: u16) -> Option<u16> {
        self.moves
            .iter()
            .find(|(_, to)| *to == port)
            .map(|(from, _)| *from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, u16)]) -> Result<PortMap, String> {
        PortMap::parse(&pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect())
    }

    #[test]
    fn a_move_applies_both_ways() {
        let m = map(&[("10881", 20881), ("5001", 25001)]).unwrap();
        assert_eq!(m.outbound(10881), Some(20881));
        assert_eq!(m.outbound(10882), None);
        assert_eq!(m.inbound(20881), Some(10881));
        assert_eq!(m.inbound(10881), None);
    }

    #[test]
    fn bad_or_ambiguous_moves_are_rejected() {
        assert!(map(&[("x", 1)]).is_err(), "not a number");
        assert!(map(&[("0", 1)]).is_err(), "port zero");
        assert!(map(&[("1", 0)]).is_err(), "to zero");
        assert!(map(&[("1", 1)]).is_err(), "no change");
        assert!(map(&[("1", 3), ("2", 3)]).is_err(), "two onto one");
        assert!(map(&[]).unwrap().is_empty());
    }
}
