use crate::yaml::Node;
use openidea_plugin::{Position, Range, text};
use std::net::IpAddr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ports {
    first: u16,
    last: u16,
}

impl Ports {
    fn read(value: &str) -> Result<Self, Problem> {
        let (a, b) = value.split_once('-').unwrap_or((value, value));
        let first = a.parse().map_err(|_| Problem::Number)?;
        let last = b.parse().map_err(|_| Problem::Number)?;
        if first == 0 || last < first {
            return Err(Problem::Number);
        }
        Ok(Self { first, last })
    }

    fn width(self) -> u16 {
        self.last - self.first
    }
}

impl std::fmt::Display for Ports {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.first)?;
        if self.first != self.last {
            write!(f, "-{}", self.last)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    Variable,
    Number,
    Address,
    Width,
    Protocol,
}

#[derive(Debug, PartialEq)]
pub struct Binding {
    pub ip: Option<IpAddr>,
    pub published: Option<Ports>,
    pub target: Ports,
    pub protocol: String,
}

impl Binding {
    pub fn pool(&self) -> bool {
        self.target.width() == 0 && self.published.is_some_and(|p| p.width() > 0)
    }

    /// First overlapping *reserved* port, without expanding ranges. A pool
    /// allocates just one free port at runtime and isn't a fixed reservation.
    pub fn overlaps(&self, other: &Self) -> Option<u16> {
        let (a, b) = (self.published?, other.published?);
        if self.protocol != other.protocol || self.pool() || other.pool() {
            return None;
        }
        if let (Some(left), Some(right)) = (self.ip, other.ip)
            && (left.is_ipv4() != right.is_ipv4()
                || (left != right && !left.is_unspecified() && !right.is_unspecified()))
        {
            return None;
        }
        let start = a.first.max(b.first);
        (start <= a.last.min(b.last)).then_some(start)
    }
}

#[derive(Debug)]
pub struct Port {
    pub range: Range,
    pub binding: Result<Binding, Problem>,
    pub declared_host: Option<Ports>,
    anchored: bool,
}

impl Port {
    pub fn parse(node: &Node) -> Self {
        let value = node
            .get("published")
            .or_else(|| node.get("target"))
            .unwrap_or(node);
        let binding = binding(node);
        // Even when the target or protocol depends on the environment, a
        // literal host port must remain unavailable for suggested edits.
        let declared_host = match &binding {
            Ok(b) => b.published,
            Err(_) => declared_host(node),
        };
        Self {
            range: value.range,
            binding,
            declared_host,
            anchored: value.anchored,
        }
    }

    /// Only edit the digits of a single, literal host port. Quoting, host
    /// address, container port, protocol and any inline comments stay intact.
    pub fn host_literal(&self, input: &str) -> Option<(u16, Range)> {
        let host = self.binding.as_ref().ok()?.published?;
        if self.anchored || host.width() != 0 {
            return None;
        }
        let Range { start, end } = self.range;
        let raw = input.get(text::offset(input, start)?..text::offset(input, end)?)?;
        if !raw.is_ascii() || raw.contains('\\') {
            return None;
        }
        let address = raw.rsplit_once(':').map_or(raw, |(left, _)| left);
        let number = address.rsplit(':').next()?;
        if number != host.first.to_string() {
            return None;
        }
        let end = Position::new(start.line, start.character + address.len() as u32);
        let start = Position::new(start.line, end.character - number.len() as u32);
        Some((host.first, Range::new(start, end)))
    }
}

fn declared_host(node: &Node) -> Option<Ports> {
    let literal = if let Some(s) = node.text() {
        // The last field before the target is the host port. Skip nested
        // defaults like ${TARGET:-${PORT:-80}} and a variable protocol.
        let (mut depth, mut start, mut host) = (0usize, 0, None);
        for (i, ch) in s.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                '/' if depth == 0 => break,
                ':' if depth == 0 => {
                    host = Some(&s[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        host?
    } else {
        node.field("published")?
    };
    Ports::read(literal).ok()
}

/// Avoid every declared range, including allocation pools and other profiles.
/// The plugin never probes the machine's network.
pub fn next_unlisted(after: u16, ports: impl Iterator<Item = Ports>) -> Option<u16> {
    let mut ranges: Vec<_> = ports.collect();
    ranges.sort_unstable();
    let mut next = after.checked_add(1)?;
    for range in ranges {
        if next < range.first {
            break;
        }
        if next <= range.last {
            next = range.last.checked_add(1)?;
        }
    }
    Some(next)
}

fn binding(node: &Node) -> Result<Binding, Problem> {
    let (ip, host, target, protocol) = if let Some(short) = node.text() {
        if short.contains('$') {
            return Err(Problem::Variable);
        }
        let (pair, protocol) = short.split_once('/').unwrap_or((short, "tcp"));
        let (addr, target) = pair.rsplit_once(':').unwrap_or(("", pair));
        let (ip, host) = addr.rsplit_once(':').unwrap_or(("", addr));
        (ip, host, target, protocol)
    } else {
        (
            node.field("host_ip").unwrap_or(""),
            node.field("published").unwrap_or(""),
            node.field("target").unwrap_or(""),
            node.field("protocol").unwrap_or("tcp"),
        )
    };
    if [ip, host, target, protocol].iter().any(|s| s.contains('$')) {
        return Err(Problem::Variable);
    }
    let ip = if ip.is_empty() {
        None
    } else {
        let addr = ip
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(ip);
        Some(
            addr.parse::<IpAddr>()
                .map_err(|_| Problem::Address)?
                .to_canonical(),
        )
    };
    let target = Ports::read(target)?;
    let published = if host.bytes().all(|b| b == b'0') {
        None
    } else {
        Some(Ports::read(host)?)
    };
    if (node.text().is_none() && target.width() > 0)
        || (target.width() != 0 && published.is_some_and(|p| p.width() != target.width()))
    {
        return Err(Problem::Width);
    }
    let protocol = protocol.to_ascii_lowercase();
    if protocol.is_empty()
        || protocol.len() > 16
        || !protocol.bytes().all(|b| b.is_ascii_alphanumeric())
        || (node.text().is_some() && !matches!(protocol.as_str(), "tcp" | "udp" | "sctp"))
    {
        return Err(Problem::Protocol);
    }
    Ok(Binding {
        ip,
        published,
        target,
        protocol,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yaml::parse;

    fn read(s: &str) -> Binding {
        binding(&parse(s).unwrap()).unwrap()
    }

    #[test]
    fn matches_short_and_long_syntax() {
        assert_eq!(
            read("'127.0.0.1:8080:80/UDP'"),
            read("{target: 80, published: '8080', host_ip: 127.0.0.1, protocol: udp}")
        );
        assert_eq!(read("8080"), read("{target: 8080}"));
        assert_eq!(read("'[::1]:8080:80'"), read("'::1:8080:80'"));
        assert_eq!(read("':80'"), read("0:80"));
        assert_eq!(read("'0000:80'"), read("0:80"));
        assert_eq!(read("'53:53/SCTP'").protocol, "sctp");
    }

    #[test]
    fn only_fixed_reservations_conflict() {
        let fixed = read("8000-8005:3000-3005");
        for other in [
            "8005:80",
            "127.0.0.1:8005:90",
            "'[::1]:8005:443'",
            "8005-8010:4000-4005",
        ] {
            assert_eq!(fixed.overlaps(&read(other)), Some(8005), "{other}");
        }
        for other in [
            "8001",
            "8000-8005:80",
            "8000:80/udp",
            "8006:80",
            "0:8000",
            "8000-8010",
            "127.0.0.1::8000",
        ] {
            assert_eq!(fixed.overlaps(&read(other)), None, "{other}");
        }
    }

    #[test]
    fn separates_address_families_and_protocols() {
        let loopback = read("127.0.0.1:8080:80");
        for other in [
            "8080:443",
            "0.0.0.0:8080:80",
            "'[::ffff:127.0.0.1]:8080:81'",
        ] {
            assert_eq!(loopback.overlaps(&read(other)), Some(8080), "{other}");
        }
        for other in [
            "192.0.2.1:8080:80",
            "'[::1]:8080:80'",
            "'[::]:8080:80'",
            "8080:80/sctp",
        ] {
            assert_eq!(loopback.overlaps(&read(other)), None, "{other}");
        }
        assert_eq!(
            read("'[::]:8080:80'").overlaps(&read("'::1:8080:81'")),
            Some(8080)
        );
    }

    #[test]
    fn no_expansion_of_variables_or_large_ranges() {
        for s in [
            "'${PORT:-8080}:8080'",
            "'$IP:8000:80'",
            "{target: 80, published: '$PORT'}",
        ] {
            assert_eq!(binding(&parse(s).unwrap()), Err(Problem::Variable));
        }
        assert_eq!(
            read("1-65535:1-65535").overlaps(&read("65535:1")),
            Some(65535)
        );
    }

    #[test]
    fn validates_numbers_ranges_and_addresses() {
        for (s, problem) in [
            ("65536:80", Problem::Number),
            ("1:0", Problem::Number),
            ("9-8:80", Problem::Number),
            ("42:80-81", Problem::Width),
            ("1-2:80-82", Problem::Width),
            ("localhost:5000:80", Problem::Address),
            ("99:88/", Problem::Protocol),
            ("99:88/http", Problem::Protocol),
            ("{target: 80-82, published: 10-12}", Problem::Width),
        ] {
            assert_eq!(binding(&parse(s).unwrap()), Err(problem), "{s}");
        }
    }
}
