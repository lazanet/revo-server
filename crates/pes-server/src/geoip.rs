//! The continent an IPv4 address is on, for lobbies kept to some continents
//! (a lobby's `continents`).
//!
//! The table is the operator's own: a text file of `first,last,continent`
//! lines, the two addresses dotted and the continent one of `AF`, `AN`,
//! `AS`, `EU`, `NA`, `OC`, `SA` (chosen format: any free range table converts
//! to it in one pass). Lines that do not read are skipped and counted.

use std::net::{IpAddr, Ipv4Addr};

/// Every range, sorted by its first address.
#[derive(Debug, Default)]
pub struct GeoIp {
    ranges: Vec<(u32, u32, String)>,
}

impl GeoIp {
    /// Read a table; returns it and the number of lines skipped.
    pub fn parse(text: &str) -> (Self, usize) {
        let mut skipped = 0;
        let mut ranges = Vec::new();
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let parts: Vec<&str> = line.split(',').map(str::trim).collect();
            let read = || -> Option<(u32, u32, String)> {
                let first: Ipv4Addr = parts.first()?.parse().ok()?;
                let last: Ipv4Addr = parts.get(1)?.parse().ok()?;
                let continent = parts.get(2)?.to_ascii_uppercase();
                pes_world::world::continent_bit(&continent)?;
                Some((u32::from(first), u32::from(last), continent))
            };
            match read() {
                Some(r) => ranges.push(r),
                None => skipped += 1,
            }
        }
        ranges.sort_by_key(|r| r.0);
        (Self { ranges }, skipped)
    }

    pub fn load(path: &str) -> std::io::Result<(Self, usize)> {
        Ok(Self::parse(&std::fs::read_to_string(path)?))
    }

    /// The continent of `ip`, where the table has it.
    pub fn continent(&self, ip: IpAddr) -> Option<String> {
        let v4 = match ip {
            IpAddr::V4(v4) => v4,
            IpAddr::V6(v6) => v6.to_ipv4_mapped()?,
        };
        let n = u32::from(v4);
        let i = self.ranges.partition_point(|r| r.0 <= n);
        let (first, last, continent) = self.ranges.get(i.checked_sub(1)?)?;
        (*first <= n && n <= *last).then(|| continent.clone())
    }

    pub fn len(&self) -> usize {
        self.ranges.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_found_in_its_range() {
        let (table, skipped) = GeoIp::parse(
            "# first,last,continent\n1.0.0.0,1.0.0.255,oc\n2.0.0.0,2.255.255.255,EU\nnonsense\n",
        );
        assert_eq!((table.len(), skipped), (2, 1));
        assert_eq!(
            table.continent("2.10.0.1".parse().unwrap()).as_deref(),
            Some("EU")
        );
        assert_eq!(
            table.continent("1.0.0.7".parse().unwrap()).as_deref(),
            Some("OC")
        );
        assert_eq!(table.continent("1.0.1.0".parse().unwrap()), None);
        assert_eq!(table.continent("0.1.0.0".parse().unwrap()), None);
    }
}
