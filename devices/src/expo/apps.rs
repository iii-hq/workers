//! The few fixed things done with an app on an Expo simulator, as far as its
//! two servers have a way for them: serve-emu's `/api/apps/*`, and serve-sim's
//! actions, which go over its `/exec-ws` line.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::Method;
use reqwest::header::{self, HeaderValue};
use serde_json::{Value, json};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::{self, Message, client::IntoClientRequest};

use super::preview::{Preview, unreachable};
use crate::commands::{Do, app_id, web_address};
use crate::models::Platform;
use crate::source::{Failure, other};

/// serve-sim itself waits up to half a minute for an app.
const ACTION_WITHIN: Duration = Duration::from_secs(60);
/// The line has one answer to one action.
const ACTION: u64 = 1;

/// The action and what it is told, on an iPhone.
fn action(what: Do<'_>, device: &str) -> Result<(&'static str, Value), String> {
    Ok(match what {
        Do::Launch(app) => {
            let app = app_id(app)?;
            // One that runs already only comes to the front, as on a pool.
            let how = json!({ "udid": device, "bundleId": app, "restart": false });
            ("app.launch", how)
        }
        Do::Terminate(app) => {
            let app = app_id(app)?;
            ("app.stop", json!({ "udid": device, "bundleId": app }))
        }
        Do::OpenUrl(url) => {
            let url = web_address(url)?;
            let scheme = url.split(':').next().unwrap_or_default();
            if !["http", "https"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
            {
                return Err(
                    "an Expo simulator opens web addresses only; start the app itself with \
                     devices::apps::launch"
                        .into(),
                );
            }
            // It wants to know which app gets it. For the web that is Safari.
            let how = json!({ "udid": device, "bundleId": "com.apple.mobilesafari", "url": url });
            ("app.openUrl", how)
        }
        Do::Copy(text) => ("clipboard.write", json!({ "udid": device, "text": text })),
        Do::Screenshot => return Err("that is no action".into()),
    })
}

/// What is said when the simulator didn't do it. Its own words can hold paths
/// of Expo's computer.
fn did_not(what: Do<'_>) -> Failure {
    other(match what {
        Do::Launch(_) | Do::Terminate(_) => "no such app on this device, or it did not start",
        Do::OpenUrl(_) => "no app on this device opens that address",
        Do::Screenshot | Do::Copy(_) => "the device did not answer; try again",
    })
}

impl Preview {
    pub async fn exec(&self, what: Do<'_>) -> Result<Vec<u8>, Failure> {
        if matches!(what, Do::Screenshot) {
            return self.hub.screenshot(self.platform, &self.device).await;
        }
        match self.platform {
            Platform::Ios => self.act(what).await,
            Platform::Android => self.app(what).await,
        }?;
        Ok(Vec::new())
    }

    async fn app(&self, what: Do<'_>) -> Result<(), Failure> {
        let (route, app) = match what {
            Do::Launch(app) => ("launch", app),
            Do::Terminate(app) => ("force-stop", app),
            Do::OpenUrl(_) => {
                return Err(other(
                    "Expo has no way to open an address on Android; start the browser with \
                     devices::apps::launch and type it there",
                ));
            }
            Do::Copy(_) | Do::Screenshot => {
                return Err(other(
                    "an Android device at Expo takes only letters a US keyboard has",
                ));
            }
        };
        let app = app_id(app).map_err(other)?;
        let url = self.route(&["api", "apps", route]);
        let request = self.request(Method::POST, url).timeout(ACTION_WITHIN);
        let (status, _) = self
            .send(request.json(&json!({ "packageName": app })))
            .await?;
        if status.is_success() {
            Ok(())
        } else if status.is_server_error() {
            Err(unreachable())
        } else {
            Err(did_not(what))
        }
    }

    async fn act(&self, what: Do<'_>) -> Result<(), Failure> {
        let (action, params) = action(what, &self.device).map_err(other)?;
        let mut url = self.route(&["exec-ws"]);
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme).map_err(|()| unreachable())?;
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| unreachable())?;
        let token = self.token.expose();
        let bearer = HeaderValue::try_from(format!("Bearer {token}")).map_err(|_| unreachable())?;
        request.headers_mut().insert(header::AUTHORIZATION, bearer);
        let acting = async {
            let (mut line, _) = match connect_async(request).await {
                Ok(opened) => opened,
                Err(tungstenite::Error::Http(answer)) if answer.status().is_client_error() => {
                    return Err(other("this simulator at Expo offers no way to do that"));
                }
                Err(_) => return Err(unreachable()),
            };
            // The line has a door of its own, which takes the token as a message.
            let order = json!({ "id": ACTION, "action": action, "params": params });
            for message in [json!({ "token": token }), order] {
                let sent = line.send(Message::text(message.to_string())).await;
                sent.map_err(|_| unreachable())?;
            }
            while let Some(Ok(heard)) = line.next().await {
                let Message::Text(text) = heard else { continue };
                let said: Value = serde_json::from_str(text.as_str()).unwrap_or_default();
                if said["id"] == ACTION {
                    let _ = line.close(None).await;
                    let done = said["exitCode"] == 0 && said.get("error").is_none();
                    return if done { Ok(()) } else { Err(did_not(what)) };
                }
            }
            Err(unreachable())
        };
        let acted = tokio::time::timeout(ACTION_WITHIN, acting).await;
        acted.unwrap_or_else(|_| Err(unreachable()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_iphone_at_expo_does_the_fixed_things_and_no_other() {
        let (name, how) = action(Do::Launch("com.example.App"), "U").unwrap();
        assert_eq!((name, &how["restart"]), ("app.launch", &json!(false)));
        let (name, how) = action(Do::OpenUrl("https://example.com"), "U").unwrap();
        assert_eq!(
            (name, &how["url"]),
            ("app.openUrl", &json!("https://example.com"))
        );
        for refused in [
            Do::Launch("-w"),
            Do::Terminate("a b"),
            Do::OpenUrl("file:///etc/passwd"),
            Do::OpenUrl("myapp://open"),
        ] {
            assert!(action(refused, "U").is_err(), "{refused:?}");
        }
    }
}
