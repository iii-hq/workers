//! Files people send with a message. A small text file and a PDF go to the model
//! as text in the ADE's `<attached-file …>` envelope, a picture as a picture; of
//! any other the model gets the name and the id, for `slack::files::read`.

use futures_util::future::join_all;

use crate::deps::Deps;
use crate::functions::read::{self, Block};
use crate::types::SlackFile;

/// Largest text file whose content goes with the message, and most of a PDF's text.
const INLINE_BYTES: u64 = 100 * 1024;
/// Most files whose content goes with one message.
const INLINE_FILES: usize = 5;

/// The files of a message: an envelope for each, in order, and the pictures.
#[derive(Debug, Default)]
pub struct Attached {
    pub text: String,
    pub pictures: Vec<Block>,
}

pub async fn attached(deps: &Deps, files: &[SlackFile]) -> Attached {
    let mut left = INLINE_FILES;
    let contents = join_all(files.iter().map(|file| {
        let wanted = goes_along(file) && left > 0;
        left -= usize::from(wanted);
        async move {
            if !wanted {
                return None;
            }
            match read::content(deps, &file.id, None, read::MESSAGE_PICTURE).await {
                Ok(content) => Some(content),
                Err(error) => {
                    tracing::warn!(%error, file = file.id, "an attached file could not be read");
                    None
                }
            }
        }
    }))
    .await;
    let mut out = Attached::default();
    for (file, content) in files.iter().zip(contents) {
        let attributes = attributes(file);
        let Some(content) = content else {
            out.text.push_str(&format!(
                "\n<attached-file {attributes} read-with=\"slack::files::read\" />"
            ));
            continue;
        };
        out.pictures.extend(content.picture.clone());
        let picture = match content.picture {
            Some(_) => format!(" picture=\"{}\"", out.pictures.len()),
            None => String::new(),
        };
        out.text.push_str(&format!(
            "\n<attached-file {attributes}{picture}>\n{}\n</attached-file>",
            read::window(&content.text, 0, INLINE_BYTES as usize, char::len_utf8)
                .replace("</attached-file", "<\\/attached-file")
        ));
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

/// Whether its content goes with the message.
fn goes_along(file: &SlackFile) -> bool {
    let mime = file.mimetype.as_deref().unwrap_or_default();
    let text = mime.starts_with("text/")
        || ["json", "yaml", "xml", "toml", "javascript", "x-sh", "sql"]
            .iter()
            .any(|kind| {
                mime == format!("application/{kind}") || mime.ends_with(&format!("+{kind}"))
            });
    read::is_picture(mime)
        || read::is_pdf(mime)
        || text && file.size.is_some_and(|size| size <= INLINE_BYTES)
}
