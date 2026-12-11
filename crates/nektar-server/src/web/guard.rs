//! Which addresses a page may be opened at: public ones only. No loopback, private,
//! link-local or reserved address, whether the URL names it or a name resolves to it, so a page
//! the model asks for can't reach this machine's own services or its network. The resolver
//! here is the one the connection uses: a name can't answer a public address to the check and
//! this machine to the connection (DNS rebinding).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::Url;

use super::WebError;

/// An address on the internet: not this machine, a private network, a link-local, shared,
/// documentation, benchmarking, multicast or reserved range.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => is_public_v4(v4),
            None => is_public_v6(ip),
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
        || (a == 100 && (64..128).contains(&b)) // shared, carrier-grade NAT
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 198 && (18..20).contains(&b)) // benchmarking
        || a >= 240) // reserved
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (first & 0xfe00) == 0xfc00 // unique local
        || (first & 0xffc0) == 0xfe80 // link-local
        || first == 0x2001 && ip.segments()[1] == 0x0db8 // documentation
        || first == 0x0064 && ip.segments()[1] == 0xff9b) // NAT64, a v4 address inside
}

/// An address the page may open: http or https, and, when it names a literal address, a public
/// one. Names are checked when they're resolved, by [`PublicResolver`].
pub(super) fn check_literal_address(url: &Url) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("http and https links only".into());
    }
    match url.host() {
        None => Err("http and https links only".into()),
        Some(url::Host::Ipv4(ip)) if !is_public(ip.into()) => {
            Err(format!("not a public address: {ip}"))
        }
        Some(url::Host::Ipv6(ip)) if !is_public(ip.into()) => {
            Err(format!("not a public address: {ip}"))
        }
        Some(_) => Ok(()),
    }
}

/// The address checked before anything is sent, so a private one is a bad request, not a
/// network failure.
pub(super) async fn check_public_url(url: &Url) -> Result<(), WebError> {
    check_literal_address(url).map_err(WebError::BadRequest)?;
    if let Some(url::Host::Domain(name)) = url.host() {
        let addresses = public_addresses(name).await;
        addresses.map_err(|error| match error {
            Resolution::NotPublic(message) => WebError::BadRequest(message),
            Resolution::Failed(message) => WebError::Failed(message),
        })?;
    }
    Ok(())
}

enum Resolution {
    NotPublic(String),
    Failed(String),
}

/// A name's addresses, every one of them public.
async fn public_addresses(name: &str) -> Result<Vec<SocketAddr>, Resolution> {
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host((name, 0))
        .await
        .map_err(|e| Resolution::Failed(format!("{name}: {e}")))?
        .collect();
    if addresses.is_empty() {
        return Err(Resolution::Failed(format!("no address for {name}")));
    }
    if addresses.iter().any(|a| !is_public(a.ip())) {
        return Err(Resolution::NotPublic(format!(
            "not a public address: {name}"
        )));
    }
    Ok(addresses)
}

/// Resolves names for the page client, refusing any that answers a non-public address: the
/// connection then uses the addresses that were checked.
pub(super) struct PublicResolver;

impl Resolve for PublicResolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            match public_addresses(name.as_str()).await {
                Ok(addresses) => Ok(Box::new(addresses.into_iter()) as Addrs),
                Err(Resolution::NotPublic(message) | Resolution::Failed(message)) => {
                    Err(message.into())
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses_only() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!is_public(private.parse().unwrap()), "{private}");
        }
        for public in ["93.184.216.34", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(is_public(public.parse().unwrap()), "{public}");
        }
    }

    #[test]
    fn literal_addresses_are_checked() {
        let check = |u: &str| check_literal_address(&Url::parse(u).unwrap());
        assert!(check("http://127.0.0.1:8790/health").is_err());
        assert!(check("http://[::1]/").is_err());
        assert!(check("file:///etc/passwd").is_err());
        assert!(check("https://example.com/").is_ok());
    }

    #[tokio::test]
    async fn a_name_for_this_machine_is_refused() {
        let url = Url::parse("http://localhost:8790/").unwrap();
        assert!(matches!(
            check_public_url(&url).await,
            Err(WebError::BadRequest(_))
        ));
    }
}
