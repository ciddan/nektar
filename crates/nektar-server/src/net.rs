//! Which addresses are on the internet. What the model asks for (a page, a file, a package) is
//! fetched at a public address only: the model may have been talked into anything by what it
//! read, and must not reach this machine's own services or its network through this server.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// What is made of an address in `64:ff9b::/96`, NAT64's well-known prefix. On a network with
/// IPv6 alone that is how a name whose server has IPv4 alone resolves, the IPv4 address being the
/// last 32 bits.
///
/// The two who ask differ, as they did before there was one judge for both; which of them is
/// right is for the security review to decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nat64 {
    /// it is as public as the IPv4 address inside: for installs (fetch_proxy.rs)
    AsInside,
    /// it isn't public, whatever is inside: for pages, downloads and the map's services
    /// (web/guard.rs)
    Refused,
}

/// Whether `ip` is an address on the internet: not this machine's, a private network's,
/// link-local, shared (as Tailscale's), for documentation or benchmarks, multicast, reserved, nor
/// one that hides another address that isn't public.
pub fn is_public(ip: IpAddr, nat64: Nat64) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => is_public_v4(v4),
            None => is_public_v6(ip, nat64),
        },
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || a == 0
        // shared address space (carrier-grade NAT, Tailscale's)
        || (a == 100 && (64..128).contains(&b))
        // IETF protocol assignments
        || (a == 192 && b == 0 && c == 0)
        // 6to4 relays
        || (a == 192 && b == 88 && c == 99)
        // benchmarking
        || (a == 198 && (18..20).contains(&b))
        // reserved
        || a >= 240)
}

fn is_public_v6(ip: Ipv6Addr, nat64: Nat64) -> bool {
    let s = ip.segments();
    if nat64 == Nat64::AsInside && s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let [.., a, b, c, d] = ip.octets();
        return is_public_v4(Ipv4Addr::new(a, b, c, d));
    }
    // 6to4: the IPv4 address it reaches is the 32 bits after the prefix
    if s[0] == 0x2002 {
        let [_, _, a, b, c, d, ..] = ip.octets();
        return is_public_v4(Ipv4Addr::new(a, b, c, d));
    }
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        // IPv4-compatible (::a.b.c.d), long deprecated
        || s[..6] == [0; 6]
        // NAT64, which hides an IPv4 address, and a network's own (64:ff9b:1::/48)
        || (s[0] == 0x64 && s[1] == 0xff9b)
        // unique local
        || (s[0] & 0xfe00) == 0xfc00
        // link-local, and site-local, long deprecated
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        // Teredo, which hides an IPv4 address
        || (s[0] == 0x2001 && s[1] == 0)
        // documentation
        || (s[0] == 0x2001 && s[1] == 0x0db8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    /// Every range that isn't public: its first and its last address, then the public ones beside
    /// it, where those are public.
    const NOT_PUBLIC: [&str; 22] = [
        // this network
        "0.0.0.0 0.255.255.255 | 1.0.0.0",
        // private
        "10.0.0.0 10.255.255.255 | 9.255.255.255 11.0.0.0",
        // shared
        "100.64.0.0 100.127.255.255 | 100.63.255.255 100.128.0.0",
        // loopback
        "127.0.0.0 127.255.255.255 | 126.255.255.255 128.0.0.0",
        // link-local
        "169.254.0.0 169.254.255.255 | 169.253.255.255 169.255.0.0",
        // private
        "172.16.0.0 172.31.255.255 | 172.15.255.255 172.32.0.0",
        // IETF's
        "192.0.0.0 192.0.0.255 | 191.255.255.255 192.0.1.0",
        // documentation
        "192.0.2.0 192.0.2.255 | 192.0.1.255 192.0.3.0",
        // 6to4 relays
        "192.88.99.0 192.88.99.255 | 192.88.98.255 192.88.100.0",
        // private
        "192.168.0.0 192.168.255.255 | 192.167.255.255 192.169.0.0",
        // benchmarking
        "198.18.0.0 198.19.255.255 | 198.17.255.255 198.20.0.0",
        // documentation
        "198.51.100.0 198.51.100.255 | 198.51.99.255 198.51.101.0",
        // documentation
        "203.0.113.0 203.0.113.255 | 203.0.112.255 203.0.114.0",
        // multicast
        "224.0.0.0 239.255.255.255 | 223.255.255.255",
        // reserved, and broadcast
        "240.0.0.0 255.255.255.255 |",
        // unspecified, loopback, IPv4-compatible
        ":: ::ffff:ffff | ::1:0:0",
        // around NAT64's well-known prefix, a network's own among them; the prefix itself is below
        "64:ff9b::1:0:0 64:ff9b:ffff:ffff:ffff:ffff:ffff:ffff | 64:ff9a:ffff::1 64:ff9c::",
        // Teredo
        "2001:: 2001:0:ffff:ffff:ffff:ffff:ffff:ffff | 2001:1::",
        // documentation
        "2001:db8:: 2001:db8:ffff:ffff:ffff:ffff:ffff:ffff | 2001:db7:ffff::1 2001:db9::",
        // unique local
        "fc00:: fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff | fbff:ffff::1 fe00::",
        // link-local, and site-local after it
        "fe80:: feff:ffff:ffff:ffff:ffff:ffff:ffff:ffff | fe7f:ffff::1",
        // multicast
        "ff00:: ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff |",
    ];

    /// Whether `text` is public to both who ask, who make the same of it.
    fn is_public_to_both(text: &str) -> bool {
        let judged = [Nat64::AsInside, Nat64::Refused].map(|nat64| is_public(ip(text), nat64));
        assert_eq!(judged[0], judged[1], "{text}");
        judged[0]
    }

    #[test]
    fn no_address_of_these_ranges_is_public_and_those_beside_them_are() {
        for range in NOT_PUBLIC {
            let (inside, beside) = range.split_once('|').unwrap();
            for inside in inside.split_whitespace() {
                assert!(!is_public_to_both(inside), "{inside}");
            }
            for beside in beside.split_whitespace() {
                assert!(is_public_to_both(beside), "{beside}");
            }
        }
    }

    #[test]
    fn nat64_s_well_known_prefix_is_as_the_address_inside_to_installs_and_refused_to_pages() {
        for (inside, public) in [
            ("0.0.0.0", false),
            ("10.1.2.3", false),
            ("100.100.100.100", false),
            ("127.0.0.1", false),
            ("169.254.169.254", false),
            ("192.88.99.1", false),
            ("192.168.1.1", false),
            ("255.255.255.255", false),
            ("1.1.1.1", true),
            ("104.16.0.1", true),
            ("223.255.255.255", true),
        ] {
            let outer = ip(&format!("64:ff9b::{inside}"));
            assert_eq!(is_public(outer, Nat64::AsInside), public, "{inside}");
            assert!(!is_public(outer, Nat64::Refused), "{inside}");
        }
    }

    #[test]
    fn an_address_with_another_inside_is_as_public_as_that() {
        for (outer, public) in [
            // IPv4-mapped
            ("::ffff:127.0.0.1", false),
            ("::ffff:192.168.1.1", false),
            ("::ffff:93.184.216.34", true),
            // 6to4
            ("2002:7f00:1::1", false),
            ("2002:c0a8:0101::1", false),
            ("2002:a9fe:a9fe::1", false),
            ("2002:6810:1::1", true),
            // a network's own NAT64 and Teredo, whatever they hide
            ("64:ff9b:1::6810:1", false),
            ("2001:0:4136:e378::1", false),
            // IPv4-compatible
            ("::7f00:1", false),
            ("::8.8.8.8", false),
        ] {
            assert_eq!(is_public_to_both(outer), public, "{outer}");
        }
    }

    #[test]
    fn addresses_met_in_use_are_told_apart() {
        for private in [
            "169.254.169.254",
            "100.100.100.100",
            "fd7a:115c:a1e0::1",
            "fec0::1",
        ] {
            assert!(!is_public_to_both(private), "{private}");
        }
        for public in [
            "1.1.1.1",
            "93.184.216.34",
            "104.16.0.1",
            "151.101.0.223",
            "2606:4700:4700::1111",
            "2606:4700::6810:1",
        ] {
            assert!(is_public_to_both(public), "{public}");
        }
    }
}
