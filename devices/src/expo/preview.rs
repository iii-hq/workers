//! What runs beside an Expo simulator: `serve-sim` at the root of its address,
//! and `serve-emu` under its own path. The picture goes from there straight to
//! the browser; only the greeting that opens it passes through here.
//!
//! The token controls the simulator. It goes to this one address, and is in no
//! answer.

use std::time::Duration;

use reqwest::{Client, Method, RequestBuilder, StatusCode, redirect};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::expo_api::Screen;
use crate::hub::{Hub, Paths};
use crate::models::Platform;
use crate::pool::address;
use crate::source::{Failure, Input, Token, other};
use crate::wire::{IceServer, WebRtcSettings};

const TIMEOUT: Duration = Duration::from_secs(20);
/// As much as either server takes of a greeting.
const LONGEST_SDP: usize = 240 * 1024;
const LONGEST_ANSWER: usize = 512 * 1024;
/// As serve-sim has it, for servers and for addresses of one.
const MOST_ICE: usize = 16;

pub struct Preview {
    pub(super) http: Client,
    pub(super) origin: Url,
    pub(super) token: Token,
    pub(super) platform: Platform,
    /// What the server there calls its device. The same in every session.
    pub(super) device: String,
    pub hub: Hub,
}

pub(super) fn unreachable() -> Failure {
    Failure::Unreachable("the simulator at Expo doesn't answer; try again in a moment".into())
}

fn unreadable() -> Failure {
    other("the simulator at Expo answered something this worker can't read")
}

/// The version 4 UUID both servers want for a viewer.
fn viewer(session: &str) -> Result<&str, Failure> {
    let bytes = session.as_bytes();
    let fine = bytes.len() == 36
        && bytes.iter().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => *b == b'-',
            14 => *b == b'4',
            19 => matches!(b.to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_hexdigit(),
        });
    if fine {
        Ok(session)
    } else {
        Err(other("`session` has to be a random UUID"))
    }
}

/// Whether this can be a screen of Expo's: a host with a name, reached over
/// HTTPS, and none of this server's own network.
fn is_public(origin: &Url) -> bool {
    let own = |name: &str| {
        let last = name.rsplit('.').next().unwrap_or_default();
        !name.contains('.') || ["localhost", "local", "internal", "arpa", "lan"].contains(&last)
    };
    let named = origin
        .domain()
        .is_some_and(|name| !own(name.trim_end_matches('.')));
    origin.scheme() == "https" && named
}

impl Preview {
    /// Find out what the simulator is called there, which also says that it is
    /// ready.
    pub async fn open(screen: Screen, platform: Platform, stand_in: bool) -> Result<Self, Failure> {
        // The address holds the token once more; only where it is matters.
        let mut origin = Url::parse(&screen.address).map_err(|_| unreadable())?;
        origin.set_path("/");
        origin.set_query(None);
        origin.set_fragment(None);
        address(origin.as_str()).map_err(|_| unreadable())?;
        if !stand_in && !is_public(&origin) {
            return Err(unreadable());
        }
        let mut http = Client::builder()
            .redirect(redirect::Policy::none())
            .timeout(TIMEOUT);
        if origin.scheme() == "http" {
            http = http.no_proxy();
        }
        let hub = Hub::new(origin.clone(), screen.token.clone(), Paths::Preview);
        let mut preview = Self {
            http: http.build().map_err(|_| other("no HTTP client"))?,
            hub: hub.map_err(other)?,
            origin,
            token: screen.token,
            platform,
            device: String::new(),
        };
        let about = preview.about().await?;
        let device = match platform {
            Platform::Ios => &about["device"],
            Platform::Android => &about["serial"],
        };
        preview.device = match device.as_str().filter(|d| !d.is_empty()) {
            Some(device) => device.to_string(),
            // serve-sim answers `null` until it has its simulator.
            None => return Err(unreachable()),
        };
        Ok(preview)
    }

    /// `parts` one by one, so that a name can't lead to another route.
    pub(super) fn route(&self, parts: &[&str]) -> Url {
        let mut url = self.origin.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.clear();
            if self.platform == Platform::Android {
                path.extend(["vendor", "serve-emu"]);
            }
            path.extend(parts);
        }
        url
    }

    pub(super) fn request(&self, method: Method, url: Url) -> RequestBuilder {
        self.http
            .request(method, url)
            .bearer_auth(self.token.expose())
    }

    /// Status and body, the body no longer than it may be.
    pub(super) async fn send(
        &self,
        request: RequestBuilder,
    ) -> Result<(StatusCode, Vec<u8>), Failure> {
        let mut answer = request.send().await.map_err(|_| unreachable())?;
        let status = answer.status();
        let mut bytes = Vec::new();
        while let Some(piece) = answer.chunk().await.map_err(|_| unreachable())? {
            bytes.extend_from_slice(&piece);
            if bytes.len() > LONGEST_ANSWER {
                return Err(unreadable());
            }
        }
        Ok((status, bytes))
    }

    /// The server's own description. It holds tokens, so it is never passed on.
    async fn about(&self) -> Result<Value, Failure> {
        let request = self.request(Method::GET, self.route(&["api"]));
        let (status, bytes) = self.send(request).await?;
        if !status.is_success() {
            return Err(unreachable());
        }
        serde_json::from_slice(&bytes).map_err(|_| unreadable())
    }

    /// How a browser reaches the picture.
    pub async fn settings(&self) -> Result<WebRtcSettings, Failure> {
        let about = self.about().await?;
        // serve-sim's name for it, and serve-emu's.
        let settings = [&about["streamSettings"], &about["stream"]];
        let settings = settings.into_iter().find(|s| s.is_object());
        let settings: Settings = match settings {
            Some(settings) => Settings::deserialize(settings).map_err(|_| unreadable())?,
            None => Settings::default(),
        };
        let secret = self.token.expose();
        let fine = settings.ice_servers.len() <= MOST_ICE
            && settings.ice_servers.iter().all(|server| {
                let texts = [&server.username, &server.credential];
                let mut texts = texts.into_iter().flatten();
                let of_ice = |url: &String| {
                    let scheme = url.split(':').next().unwrap_or_default();
                    let known = ["stun", "stuns", "turn", "turns"];
                    known.iter().any(|k| scheme.eq_ignore_ascii_case(k))
                        && url.len() <= 2_048
                        && !url.contains(secret)
                };
                (1..=MOST_ICE).contains(&server.urls.len())
                    && server.urls.iter().all(of_ice)
                    && texts.all(|text| text.len() <= 1_024 && !text.contains(secret))
            });
        if !fine {
            return Err(unreadable());
        }
        Ok(WebRtcSettings {
            ice_servers: settings.ice_servers,
            ice_transport_policy: match settings.ice_transport_policy.as_deref() {
                Some("relay") => "relay".into(),
                _ => "all".into(),
            },
        })
    }

    fn webrtc(&self, what: &str, body: &Value) -> RequestBuilder {
        let mut url = match self.platform {
            Platform::Ios => self.route(&["helper", &self.device, "webrtc", what]),
            Platform::Android => self.route(&["webrtc", what]),
        };
        if self.platform == Platform::Android {
            url.query_pairs_mut().append_pair("device", &self.device);
        }
        self.request(Method::POST, url).json(body)
    }

    /// Take a browser's greeting there, and bring back the answer.
    pub async fn offer(&self, session: &str, sdp: &str) -> Result<String, Failure> {
        #[derive(Deserialize)]
        struct Greeting {
            r#type: String,
            sdp: String,
        }
        if !sdp.starts_with("v=") || sdp.len() > LONGEST_SDP {
            return Err(other("`sdp` is no offer of a browser, or too long"));
        }
        let body = json!({
            "type": "offer", "sdp": sdp, "sessionId": viewer(session)?, "codec": "h264"
        });
        let (status, bytes) = self.send(self.webrtc("offer", &body)).await?;
        if status == StatusCode::CONFLICT {
            return Err(other(
                "somebody else is just connecting to this simulator; try again in a moment",
            ));
        }
        if status.is_server_error() {
            return Err(unreachable());
        }
        if !status.is_success() {
            let status = status.as_u16();
            return Err(other(format!(
                "the simulator at Expo shows no picture (HTTP {status}); use devices::screenshot"
            )));
        }
        let answer: Greeting = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
        let fine = answer.r#type == "answer"
            && answer.sdp.len() <= LONGEST_SDP
            && !answer.sdp.contains(self.token.expose());
        if fine {
            Ok(answer.sdp)
        } else {
            Err(unreadable())
        }
    }

    pub async fn input(&self) -> Result<Input, Failure> {
        self.hub.input(self.platform, &self.device).await
    }

    /// The browser looks no more.
    pub async fn close(&self, session: &str) -> Result<(), Failure> {
        let body = json!({ "sessionId": viewer(session)? });
        let (status, _) = self.send(self.webrtc("close", &body)).await?;
        if status.is_success() {
            Ok(())
        } else {
            Err(unreachable())
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    ice_servers: Vec<IceServer>,
    ice_transport_policy: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_of_expos_is_never_in_this_servers_own_network() {
        let public = |origin: &str| is_public(&Url::parse(origin).unwrap());
        assert!(public("https://abc.preview.example.dev/"));
        for own in [
            "http://abc.example.dev/",
            "https://localhost/",
            "https://127.0.0.1/",
            "https://10.0.0.7/",
            "https://[::1]/",
            "https://router/",
            "https://nas.local/",
            "https://metadata.google.internal./",
        ] {
            assert!(!public(own), "{own}");
        }
    }

    #[test]
    fn a_viewer_is_a_random_uuid() {
        assert!(viewer("3b9d2a8c-3b4e-4f7a-9c2d-8e5b1a7f3c90").is_ok());
        for bad in [
            "",
            "3b9d2a8c-3b4e-1f7a-9c2d-8e5b1a7f3c90",
            "3b9d2a8c-3b4e-4f7a-1c2d-8e5b1a7f3c90",
            "3b9d2a8c-3b4e-4f7a-9c2d-8e5b1a7f3c9/",
            "3b9d2a8c3b4e4f7a9c2d8e5b1a7f3c90",
        ] {
            assert!(viewer(bad).is_err(), "{bad}");
        }
    }
}
