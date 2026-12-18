//! On-demand image reads for the artifacts panel.
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::graphics::{Graphics, Picture};
use crate::{engine::Engine, images};

pub(crate) enum Preview {
    WaitingForTerminal(String),
    Loading(u64),
    Ready(u64, Picture),
}

#[derive(Clone, Debug)]
pub(super) enum Source {
    Attachment(String),
    Block { entry: String, index: usize },
    File(String),
    Draft(Arc<images::PastedImage>),
}

impl Source {
    pub(super) fn from_artifact(category: &str, item: &Value) -> Option<Self> {
        if category != "images"
            && !(category == "attachments" && item["mime"].as_str()?.starts_with("image/"))
        {
            return None;
        }
        if let Some(id) = item["attachment_id"].as_str().filter(|s| !s.is_empty()) {
            return Some(Self::Attachment(id.into()));
        }
        if category == "attachments" {
            return Some(Self::File(item["path"].as_str()?.into()));
        }
        Some(Self::Block {
            entry: item["entry_id"].as_str()?.into(),
            index: usize::try_from(item["block_index"].as_u64()?).ok()?,
        })
    }

    pub(super) async fn load(
        self,
        engine: Engine,
        session: Option<String>,
        root: Option<String>,
        graphics: Graphics,
    ) -> Result<Picture> {
        let decode =
            move |data: &str| images::decode_preview(data).map(|image| graphics.prepare(image));
        let data = match self {
            Self::Draft(image) => {
                return tokio::task::spawn_blocking(move || decode(&image.data)).await?;
            }
            Self::Attachment(id) => {
                let session = session.context("No conversation is open")?;
                let mut reply = engine
                    .call(
                        "session::get-attachment",
                        json!({
                            "session_id":session,"attachment_id":id,"include_data":true
                        }),
                    )
                    .await?;
                reply.get_mut("data").map(Value::take)
            }
            Self::Block { entry, index } => {
                let session = session.context("No conversation is open")?;
                let mut reply = engine
                    .call(
                        "session::messages-range",
                        json!({
                            "session_id":session,"entry_ids":[entry],"include_image_data":true
                        }),
                    )
                    .await?;
                let message = reply
                    .get_mut("messages")
                    .and_then(Value::as_array_mut)
                    .and_then(|rows| rows.iter_mut().find(|row| row["entry_id"] == entry))
                    .context("Image message is missing")?;
                let block = message
                    .pointer_mut("/message/content")
                    .and_then(Value::as_array_mut)
                    .and_then(|blocks| blocks.get_mut(index))
                    .context("Image block is missing")?;
                ensure!(
                    block["type"] == "image",
                    "Source block is no longer an image"
                );
                block.get_mut("data").map(Value::take)
            }
            Self::File(path) => {
                let root = root.context("Conversation has no working folder")?;
                let mut reply = engine
                    .call(
                        "coder::read-file",
                        json!({
                            "path":path,"encoding":"base64",
                            "max_output_bytes":images::MAX_SOURCE_BYTES.div_ceil(3) * 4,
                            "fs_scope":{"root":root,"boundary":"workspace"}
                        }),
                    )
                    .await?;
                reply.get_mut("content").map(Value::take)
            }
        };
        let Some(Value::String(data)) = data else {
            anyhow::bail!("Image bytes are unavailable")
        };
        tokio::task::spawn_blocking(move || decode(&data)).await?
    }
}
