//! Which hosts and addresses are "inside": this computer, the local
//! network, and other ranges that are not the public internet. A request
//! made for untrusted content must not reach them (a remote page could
//! read a router's settings page or a cloud metadata service).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// True for addresses that are not on the public internet: loopback,
/// private and link-local ranges, carrier NAT, multicast, reserved ranges,
/// and IPv6 addresses that carry such an IPv4 address inside.
pub fn is_private_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => private_v4(v4),
        IpAddr::V6(v6) => private_v6(v6),
    }
}

fn private_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a == 0 // "this network"
        || a == 10
        || a == 127
        || (a == 100 && (64..128).contains(&b)) // carrier NAT
        || (a == 169 && b == 254) // link-local, cloud metadata
        || (a == 172 && (16..32).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && c == 0) // protocol assignments
        || (a == 198 && (18..20).contains(&b)) // benchmarking
        || a >= 224 // multicast, reserved, broadcast
}

fn private_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    let inner = |hi: u16, lo: u16| private_v4(Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8));
    if s[..5] == [0; 5] && (s[5] == 0 || s[5] == 0xffff) {
        // ::, ::1, ::a.b.c.d and ::ffff:a.b.c.d
        return (s[5] == 0 && s[6] == 0 && s[7] <= 1) || inner(s[6], s[7]);
    }
    (s[0] & 0xfe00) == 0xfc00 // unique local
        || (s[0] & 0xffc0) == 0xfe80 // link-local
        || (s[0] & 0xff00) == 0xff00 // multicast
        || (s[0] == 0x64 && s[1] == 0xff9b && inner(s[6], s[7])) // NAT64
        || (s[0] == 0x2002 && inner(s[1], s[2])) // 6to4
}

/// True when the host of a URL names this computer or the local network,
/// as far as the name alone can tell: an address for which
/// [`is_private_address`] holds, a number in a form only some resolvers
/// read (`127.1`, `0x7f000001`, `2130706433`), `localhost`, and names
/// under `.localhost`, `.local`, `.internal`, `.lan`, `.home.arpa` and
/// `.localdomain`. A public name can still point to a private address:
/// check the address too ([`crate::Hop::Addr`]).
pub fn is_private_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_private_address(ip);
    }
    let last = host.rsplit('.').next().unwrap_or("");
    // a last part that is a number is an address in a loose form
    if last.is_empty() || last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x") {
        return true;
    }
    const INSIDE: [&str; 6] = ["localhost", "local", "internal", "lan", "localdomain", "home.arpa"];
    INSIDE.iter().any(|n| host == *n || host.strip_suffix(n).is_some_and(|rest| rest.ends_with('.')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let private = [
            "127.0.0.1", "127.255.0.3", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254", "0.0.0.0", "100.64.0.1", "224.0.0.1", "255.255.255.255", "198.18.0.1",
            "::1", "::", "fe80::1", "fc00::1", "fd12:3456::1", "ff02::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1", "::127.0.0.1", "64:ff9b::7f00:1", "2002:7f00:1::",
        ];
        for a in private {
            assert!(is_private_address(a.parse().unwrap()), "{a} is private");
        }
        let public = ["1.1.1.1", "8.8.8.8", "172.32.0.1", "100.128.0.1", "192.169.0.1", "198.20.0.1", "2606:4700::1111", "::ffff:8.8.8.8", "64:ff9b::808:808", "2002:808:808::"];
        for a in public {
            assert!(!is_private_address(a.parse().unwrap()), "{a} is public");
        }
    }

    #[test]
    fn host_names() {
        for h in ["localhost", "LOCALHOST", "localhost.", "a.localhost", "printer.local", "db.internal", "nas.lan", "x.home.arpa", "127.0.0.1", "127.1", "2130706433", "0x7f000001", "0x7f.1", "::1", "10.0.0.8", ""] {
            assert!(is_private_host(h), "{h:?} is inside");
        }
        for h in ["example.org", "cdn.example.com", "8.8.8.8", "notlocalhost", "local.example.org", "mylan", "2606:4700::1111"] {
            assert!(!is_private_host(h), "{h:?} is outside");
        }
    }
}
