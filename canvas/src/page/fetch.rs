//! Fetching a font. Behind a trait, so that no test reaches the network.

use std::time::Duration;

use futures_util::StreamExt;

use super::fonts;
use crate::error::{Res, bad, codes, refuse};

pub const MAX_STYLE: usize = 1024 * 1024;
pub const MAX_FONT: usize = 5 * 1024 * 1024;

#[async_trait::async_trait]
pub trait Fetch: Send + Sync + 'static {
    /// The bytes at `address`, `max` of them at most.
    async fn get(&self, address: &str, max: usize) -> Res<Vec<u8>>;
}

/// Google's own servers.
pub struct Google {
    client: reqwest::Client,
}

/// Google answers by the browser that asks: this one is given woff2.
const BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
     Chrome/140.0.0.0 Safari/537.36";

impl Google {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(BROWSER)
            .https_only(true)
            // Neither server sends anybody elsewhere.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .expect("a plain HTTPS client");
        Self { client }
    }
}

impl Default for Google {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl Fetch for Google {
    async fn get(&self, address: &str, max: usize) -> Res<Vec<u8>> {
        // Whoever calls has checked it. Here too: this is the door.
        if fonts::style(address).is_none() && fonts::file(address).is_none() {
            return Err(bad(format!("{address} is not one of Google's fonts")));
        }
        let offline = |error: reqwest::Error| refuse(codes::OFFLINE, error.to_string());
        let answer = self.client.get(address).send().await.map_err(offline)?;
        let status = answer.status();
        if !status.is_success() {
            return Err(match status.as_u16() {
                400 | 404 => refuse(codes::NOT_FOUND, "Google has no such font"),
                status => refuse(codes::OFFLINE, format!("Google answered {status}")),
            });
        }
        let mut bytes = Vec::new();
        let mut parts = answer.bytes_stream();
        while let Some(part) = parts.next().await {
            bytes.extend_from_slice(&part.map_err(offline)?);
            if bytes.len() > max {
                return Err(refuse(
                    codes::TOO_BIG,
                    format!("{address} is over {max} bytes"),
                ));
            }
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn no_other_address_is_fetched() {
        for address in [
            "https://evil.test/a.css",
            "http://127.0.0.1:1/x",
            "file:///etc/passwd",
        ] {
            let refused = Google::new().get(address, 10).await.unwrap_err();
            assert_eq!(refused.code, codes::BAD_REQUEST, "{address}");
        }
    }
}
