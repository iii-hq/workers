//! Files people send with a message. A small text file goes to the model in the
//! ADE's `<attached-file …>` envelope; of any other the model gets the name and
//! the id, to read it with `slack::files::download`.

use base64::Engine;

use crate::deps::Deps;
use crate::functions::download::{DownloadReq, download};
use crate::types::SlackFile;

/// Largest text file whose content goes with the message.
const INLINE_BYTES: u64 = 100 * 1024;
/// Most files whose content goes with one message.
const INLINE_FILES: usize = 5;

/// One block per file, in order.
pub async fn blocks(deps: &Deps, files: &[SlackFile]) -> String {
    let mut out = String::new();
    let mut inlined = 0;
    for file in files {
        let content = if is_text(file) && inlined < INLINE_FILES {
            read(deps, file).await
        } else {
            None
        };
        out.push('\n');
        match content {
            Some(content) => {
                inlined += 1;
                out.push_str(&format!(
                    "<attached-file {}>\n{}\n</attached-file>",
                    attributes(file),
                    content.replace("</attached-file", "<\\/attached-file")
                ));
            }
            None => out.push_str(&format!(
                "<attached-file {} read-with=\"slack::files::download\" />",
                attributes(file)
            )),
        }
    }
    out
}

/// The files of a message kept as context, by name and id.
pub fn names(files: &[SlackFile]) -> String {
    files
        .iter()
        .map(|file| format!(" [file {}]", attributes(file)))
        .collect()
}

fn attributes(file: &SlackFile) -> String {
    let clean = |text: &str| text.replace(['"', '<', '>', '\n', '\r'], "_");
    let mut out = format!(
        "path=\"{}\" id=\"{}\"",
        clean(file.name.as_deref().unwrap_or("file")),
        clean(&file.id)
    );
    if let Some(mime) = &file.mimetype {
        out.push_str(&format!(" type=\"{}\"", clean(mime)));
    }
    if let Some(size) = file.size {
        out.push_str(&format!(" bytes=\"{size}\""));
    }
    out
}

fn is_text(file: &SlackFile) -> bool {
    let mime = file.mimetype.as_deref().unwrap_or_default();
    let text = mime.starts_with("text/")
        || ["json", "yaml", "xml", "toml", "javascript", "x-sh", "sql"]
            .iter()
            .any(|kind| {
                mime == format!("application/{kind}") || mime.ends_with(&format!("+{kind}"))
            });
    text && file.size.is_some_and(|size| size <= INLINE_BYTES)
}

async fn read(deps: &Deps, file: &SlackFile) -> Option<String> {
    let request = DownloadReq {
        file: file.id.clone(),
        workspace: None,
        use_user_token: false,
        max_bytes: Some(INLINE_BYTES),
    };
    let bytes = match download(deps, request).await {
        Ok(got) => base64::engine::general_purpose::STANDARD
            .decode(got.content_base64)
            .ok()?,
        Err(error) => {
            tracing::warn!(%error, file = file.id, "an attached file could not be read");
            return None;
        }
    };
    String::from_utf8(bytes).ok()
}
