//! What draws the pictures of the screens, and the button that brings it.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;

use super::Book;
use crate::error::Res;
use crate::ready::Ready;
use crate::worker::Worker;

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PicturesRequest {
    /// Download the browser that draws them, about 200 MB, if it is what is
    /// missing. A person decides it.
    #[serde(default)]
    pub install: Option<bool>,
}

async fn pictures(worker: Arc<Worker>, ask: PicturesRequest) -> Res<Ready> {
    Ok(match ask.install {
        Some(true) => worker.install().await,
        _ => worker.readiness().await,
    })
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::pictures",
        "See if the screens can have pictures",
        "Whether pictures of the screens can be made now, and with `install` the download of the browser that makes \
         them. It answers at once: ask again to know how far it is. canvas::on-change tells every canvas when it ends \
         (`pictures`). For the iii app: a person decides what is installed.",
        pictures,
    );
}
