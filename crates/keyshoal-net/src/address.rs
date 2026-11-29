use std::net::IpAddr;

/// Whether a peer address is on the local network, as in `desktop/sync.js`:
/// IPv4 10/8, 127/8, 172.16/12, 192.168/16 and 169.254/16; IPv6 loopback,
/// unique-local fc00::/7, and link-local fe80::/10. An outbound link-local
/// address needs an interface (scope ID); an inbound one is accepted as is.
/// IPv4-mapped IPv6 addresses are judged as IPv4.
pub fn local_address(ip: IpAddr, scope_id: u32, inbound: bool) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    };
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            a == 10
                || a == 127
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 169 && b == 254)
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback()
                || (first & 0xfe00) == 0xfc00
                || ((first & 0xffc0) == 0xfe80 && (inbound || scope_id != 0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::local_address;

    #[test]
    fn matches_the_js_rules() {
        let ok =
            |s: &str, scope: u32, inbound: bool| local_address(s.parse().unwrap(), scope, inbound);
        for yes in [
            "10.1.2.3",
            "127.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.9",
            "169.254.3.4",
            "::1",
            "fc00::1",
            "fd12::3",
            "::ffff:192.168.1.2",
        ] {
            assert!(ok(yes, 0, false), "{yes}");
        }
        for no in [
            "8.8.8.8",
            "172.15.0.1",
            "172.32.0.1",
            "192.169.0.1",
            "100.64.0.1",
            "2001:db8::1",
            "fe80::1",
            "::ffff:8.8.8.8",
            "0.0.0.0",
            "::",
        ] {
            assert!(!ok(no, 0, false), "{no}");
        }
        assert!(ok("fe80::1", 3, false));
        assert!(ok("fe80::1", 0, true));
        assert!(ok("febf::1", 2, false));
        assert!(!ok("fec0::1", 2, false));
    }
}
