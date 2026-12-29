//! Which addresses a page may be opened at: public ones only. No loopback, private,
//! link-local or reserved address, whether the URL names it or a name resolves to it, so a page
//! the model asks for can't reach this machine's own services or its network. The resolver
//! here is the one the connection uses: a name can't answer a public address to the check and
//! this machine to the connection (DNS rebinding).

use std::net::SocketAddr;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::Url;

use super::WebError;
use crate::net::{Nat64, is_public};

/// An address the page may open: http or https, and, when it names a literal address, a public
/// one. Names are checked when they're resolved, by [`PublicResolver`].
pub(super) fn check_literal_address(url: &Url) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("http and https links only".into());
    }
    match url.host() {
        None => Err("http and https links only".into()),
        Some(url::Host::Ipv4(ip)) if !is_public(ip.into(), Nat64::Refused) => {
            Err(format!("not a public address: {ip}"))
        }
        Some(url::Host::Ipv6(ip)) if !is_public(ip.into(), Nat64::Refused) => {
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
    if addresses.iter().any(|a| !is_public(a.ip(), Nat64::Refused)) {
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
