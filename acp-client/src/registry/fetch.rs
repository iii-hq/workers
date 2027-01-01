//! The way out to the registry and to the publishers' servers.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, Method, Response, redirect};
use tokio::sync::mpsc;

use super::check;

const CONNECT: Duration = Duration::from_secs(10);
/// Without a byte.
const SILENCE: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 5;

/// What a server says about a download before anybody downloads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// The address its redirects end at.
    pub address: String,
    pub size: Option<u64>,
}

#[async_trait::async_trait]
pub trait Fetch: Send + Sync {
    /// The file at `address`, of at most `max` bytes.
    async fn get(&self, address: &str, max: usize) -> Result<Vec<u8>, String>;
    /// Asks the server about the file at `address`, without the file.
    async fn look(&self, address: &str) -> Result<Seen, String>;
    /// Sends the file at `address`, of at most `max` bytes, to `to`, and
    /// tells `progress` how many bytes came with each part.
    async fn save(
        &self,
        address: &str,
        max: u64,
        to: mpsc::Sender<Vec<u8>>,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Seen, String>;
}

/// Only `https`, only names, and only to addresses anybody on the internet
/// could reach: each redirect is held to the same.
pub struct Public {
    client: Client,
}

impl Public {
    pub fn new() -> Result<Self, String> {
        let redirects = redirect::Policy::custom(|next| {
            if next.previous().len() > MAX_REDIRECTS {
                next.error("too many redirects")
            } else if !check::is_address(next.url().as_str()) {
                next.error("a redirect to an address that isn't a plain https address")
            } else {
                next.follow()
            }
        });
        let client = Client::builder()
            .user_agent(concat!("iii-acp-client/", env!("CARGO_PKG_VERSION")))
            .https_only(true)
            // A proxy would look the name up itself.
            .no_proxy()
            .referer(false)
            .redirect(redirects)
            .dns_resolver(Arc::new(PublicNames))
            .connect_timeout(CONNECT)
            .read_timeout(SILENCE)
            .build();
        let client = client.map_err(|e| format!("Could not set up the connection: {e}"))?;
        Ok(Self { client })
    }

    async fn ask(&self, method: Method, address: &str) -> Result<Response, String> {
        if !check::is_address(address) {
            return Err("Not a plain https address.".into());
        }
        let answer = self.client.request(method, address).send().await;
        let answer = answer.map_err(|e| told(&e))?;
        match answer.status() {
            status if status.is_success() => Ok(answer),
            status => Err(format!("The server answered {}.", status.as_u16())),
        }
    }
}

#[async_trait::async_trait]
impl Fetch for Public {
    async fn get(&self, address: &str, max: usize) -> Result<Vec<u8>, String> {
        let mut answer = self.ask(Method::GET, address).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = answer.chunk().await.map_err(|e| told(&e))? {
            if bytes.len() + chunk.len() > max {
                return Err(format!("The file is larger than {max} bytes."));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    async fn look(&self, address: &str) -> Result<Seen, String> {
        let answer = match self.ask(Method::HEAD, address).await {
            Ok(answer) => answer,
            // Some servers answer only a GET: its body is left unread.
            Err(_) => self.ask(Method::GET, address).await?,
        };
        let size = answer.headers().get(reqwest::header::CONTENT_LENGTH);
        let size: Option<u64> = size.and_then(|size| size.to_str().ok()?.parse().ok());
        Ok(Seen {
            address: answer.url().to_string(),
            size: size.filter(|size| *size > 0),
        })
    }

    async fn save(
        &self,
        address: &str,
        max: u64,
        to: mpsc::Sender<Vec<u8>>,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Seen, String> {
        let mut answer = self.ask(Method::GET, address).await?;
        let mut size = 0;
        while let Some(chunk) = answer.chunk().await.map_err(|e| told(&e))? {
            let part = chunk.len() as u64;
            size += part;
            if size > max {
                return Err("The download is larger than it said.".into());
            }
            // Closed when the file could not be written, which says why.
            if to.send(chunk.to_vec()).await.is_err() {
                break;
            }
            progress(part);
        }
        Ok(Seen {
            address: answer.url().to_string(),
            size: Some(size),
        })
    }
}

/// The error with its innermost reason, and without the address, which can
/// carry a signature.
fn told(error: &reqwest::Error) -> String {
    let mut reason: &dyn std::error::Error = error;
    while let Some(inner) = reason.source() {
        reason = inner;
    }
    match error.is_timeout() {
        true => "The server didn't answer in time.".into(),
        false => format!("The connection failed: {reason}."),
    }
}

/// Looks a name up and gives the connection only what it checked: a name
/// that answers otherwise a moment later is not asked again.
struct PublicNames;

impl Resolve for PublicNames {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let found = all_public(found.collect())?;
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

pub(super) fn all_public(found: Vec<SocketAddr>) -> Result<Vec<SocketAddr>, String> {
    match found.iter().all(|at| is_public(at.ip())) {
        true => Ok(found),
        false => Err("the server's name leads into a private network".into()),
    }
}

/// An address on the internet, as IANA's registries of special addresses
/// have it. Not known to be one counts as private.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a >= 224
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        // Between a provider and its customers, and Tailscale's.
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (18..20).contains(&b)))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let [a, b, ..] = ip.segments();
    // All that is given out is in 2000::/3. Left out of it: protocols' own
    // (2001::/23), examples, and 6to4, which holds an IPv4 address.
    (0x2000..0x4000).contains(&a)
        && !(a == 0x2001 && b < 0x200)
        && !(a == 0x2001 && b == 0xdb8)
        && !(a == 0x3fff && b < 0x1000)
        && a != 0x2002
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_on_the_internet_count() {
        for ip in ["1.1.1.1", "140.82.121.4", "100.128.0.1", "2606:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "100.127.255.254",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.0.0.8",
            "192.168.1.1",
            "198.18.0.1",
            "203.0.113.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "2001::1",
            "2001:db8::1",
            "2002:7f00:1::",
            "fd00::1",
            "fe80::1",
            "ff02::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn one_private_answer_refuses_the_name() {
        let at = |ip: &str| SocketAddr::new(ip.parse().unwrap(), 0);
        let public = vec![at("1.1.1.1"), at("2606:4700::1111")];
        assert_eq!(all_public(public.clone()), Ok(public));
        assert!(all_public(vec![at("1.1.1.1"), at("10.0.0.1")]).is_err());
    }

    /// Fails before it connects, so it needs no network.
    #[tokio::test]
    async fn a_name_of_this_computer_is_refused() {
        let refused = PublicNames.resolve("localhost".parse().unwrap()).await;
        assert!(refused.is_err());
        let public = Public::new().unwrap();
        for address in [
            "http://example.com/a",
            "https://localhost/a",
            "https://127.0.0.1/a",
        ] {
            assert!(public.look(address).await.is_err(), "{address}");
        }
    }
}
