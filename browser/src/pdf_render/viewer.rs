//! Read Chromium's PDF toolbar over CDP without executing page script.
//! The document dimensions (including the page count) arrive before the
//! viewer finishes loading and applies the URL's page and fit parameters.

use std::time::Duration;

use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::{browser::BrowserContextId, target};
use serde_json::{Value, json};

use crate::scrapling::cdp::CdpClient;
use crate::session::SharedBrowser;

const VIEWER: &str = "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/index.html";
const POLL: Duration = Duration::from_millis(50);

pub(super) async fn wait(
    page: &Page,
    shared: &SharedBrowser,
    context: &BrowserContextId,
    requested: u32,
) -> anyhow::Result<()> {
    let viewer = loop {
        let targets = page
            .execute(target::GetTargetsParams::default())
            .await?
            .result
            .target_infos;
        if let Some(viewer) = targets.into_iter().find(|target| {
            target.browser_context_id.as_ref() == Some(context)
                && target.r#type == "iframe"
                && target.url == VIEWER
        }) {
            break viewer;
        }
        tokio::time::sleep(POLL).await;
    };

    // chromiumoxide only drives page targets. Use a separate CDP connection
    // for the extension iframe, scoped to this render's browser context.
    let client = CdpClient::connect_websocket_url(&shared.websocket_address().await).await?;
    let attached = client
        .send(
            "Target.attachToTarget",
            json!({
                "targetId": viewer.target_id, "flatten": true
            }),
        )?
        .await?;
    let session = client.session(
        attached["sessionId"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing viewer session"))?,
    );
    loop {
        // A snapshot includes the live inputValue, unlike the value attribute.
        let snapshot = session
            .send(
                "DOMSnapshot.getSnapshot",
                json!({"computedStyleWhitelist": []}),
            )?
            .await?;
        let nodes = snapshot["domNodes"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("missing viewer nodes"))?;
        if ready(nodes, requested)? {
            return Ok(());
        }
        tokio::time::sleep(POLL).await;
    }
}

fn attr<'a>(node: &'a Value, name: &str) -> Option<&'a str> {
    node["attributes"]
        .as_array()?
        .iter()
        .find(|attribute| attribute["name"] == name)?["value"]
        .as_str()
}

fn ready(nodes: &[Value], requested: u32) -> anyhow::Result<bool> {
    let mut loaded = false;
    let mut fitted = false;
    let mut current = None;
    let mut length = None;
    for node in nodes {
        match (node["nodeName"].as_str(), attr(node, "id")) {
            (Some("VIEWER-ERROR-DIALOG" | "VIEWER-PASSWORD-DIALOG"), _) => {
                anyhow::bail!("document unavailable")
            }
            (Some("CR-PROGRESS"), Some("progress")) => {
                loaded =
                    attr(node, "aria-valuenow") == Some("100") && attr(node, "hidden").is_some();
            }
            (Some("CR-ICON-BUTTON"), Some("fit")) => {
                // The toggle advertises the *next* action after fit-to-page.
                fitted = attr(node, "iron-icon") == Some("pdf:fit-page-width");
            }
            (Some("INPUT"), Some("pageSelector")) => {
                current = node["inputValue"]
                    .as_str()
                    .and_then(|s| s.parse::<u32>().ok());
            }
            (Some("SPAN"), Some("pagelength")) => {
                length = node["childNodeIndexes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find_map(|index| {
                        let child = nodes.get(usize::try_from(index.as_u64()?).ok()?)?;
                        if child["nodeName"] != "#text" {
                            return None;
                        }
                        child["nodeValue"].as_str()?.trim().parse::<u32>().ok()
                    });
            }
            _ => {}
        }
    }
    Ok(loaded && fitted && length.is_some_and(|n| n > 0 && current == Some(requested.min(n))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_load_then_fit_and_the_delayed_page_transition() {
        let mut nodes = vec![
            json!({"nodeName":"SPAN","attributes":[{"name":"id","value":"pagelength"}],"childNodeIndexes":[1]}),
            json!({"nodeName":"#text","nodeValue":"2"}),
            json!({"nodeName":"INPUT","attributes":[{"name":"id","value":"pageSelector"}],"inputValue":"1"}),
            json!({"nodeName":"CR-PROGRESS","attributes":[{"name":"id","value":"progress"},{"name":"aria-valuenow","value":"50"}]}),
            json!({"nodeName":"CR-ICON-BUTTON","attributes":[{"name":"id","value":"fit"},{"name":"iron-icon","value":"pdf:fit-page-height"}]}),
        ];
        assert!(!ready(&nodes, 1).unwrap());
        nodes[3]["attributes"][1]["value"] = json!("100");
        nodes[3]["attributes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"hidden","value":""}));
        assert!(!ready(&nodes, 1).unwrap());
        nodes[4]["attributes"][1]["value"] = json!("pdf:fit-page-width");
        assert!(ready(&nodes, 1).unwrap());
        nodes[3]["attributes"][1]["value"] = json!("99");
        assert!(!ready(&nodes, 1).unwrap());
        nodes[3]["attributes"][1]["value"] = json!("100");
        assert!(!ready(&nodes, 2).unwrap());
        nodes[2]["inputValue"] = json!("2");
        assert!(ready(&nodes, 2).unwrap());
        assert!(ready(&nodes, 5).unwrap());
        nodes[1]["nodeValue"] = json!("0");
        assert!(!ready(&nodes, 2).unwrap());
        nodes[1]["nodeValue"] = json!("2");
        for dialog in ["VIEWER-ERROR-DIALOG", "VIEWER-PASSWORD-DIALOG"] {
            nodes.push(json!({"nodeName": dialog}));
            assert!(ready(&nodes, 2).is_err());
            nodes.pop();
        }
    }
}
