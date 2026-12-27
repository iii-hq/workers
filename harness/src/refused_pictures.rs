//! A picture the provider will not read is left out, and the turn goes on.
//!
//! A damaged picture, or one whose bytes are not what its type says, stays in
//! the transcript and goes out with every later message, so one refusal would
//! be every later turn's refusal too. When a refusal names a picture:
//!
//! 1. The pictures the provider has not taken before (those after the last
//!    reply) are left out and the step is asked again, uncounted. When there
//!    are none, every picture in the request is. At most [`RETRIES`] times.
//! 2. Once a reply comes, a `notice` ([`LEFT_OUT`]) tells the person and keeps
//!    the pictures' digests, so later requests to that model go without them.
//!    Another model gets them: it may well read them. So does this one when
//!    the picture is sent again after the notice.
//!
//! The transcript keeps every picture; only the copy for the model changes.

use std::collections::{HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::clients::LoadedEntry;
use crate::clients::router::ChatOutcome;
use crate::types::content::ContentBlock;
use crate::types::event::StopReason;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnRecord;

/// The notice's `reason`.
pub const LEFT_OUT: &str = "pictures-left-out";

/// What the model reads in the picture's place.
const MARKER: &str = "[picture left out: the model's provider could not read it; if it matters, say so and ask for it again]";

/// What providers call a picture in a refusal, lowercased.
const PICTURE_WORDS: [&str; 5] = ["image", "picture", "media_type", "media type", "mime type"];

/// How often a step is asked again without pictures: once without the new
/// ones, once without any.
const RETRIES: u32 = 2;

/// What a turn leaves out until a reply comes without it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RefusedPictures {
    /// The pictures' digests.
    #[serde(default)]
    pub pictures: Vec<String>,
    /// How often the step was asked again.
    #[serde(default)]
    pub retries: u32,
}

impl RefusedPictures {
    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }

    pub fn add(&mut self, pictures: Vec<String>) {
        self.pictures.extend(pictures);
        self.retries += 1;
    }
}

/// The pictures to leave out after `outcome`: none unless the provider
/// refused the request over a picture. `sent` is the request's messages,
/// `known` what the turn left out already.
pub fn refused(outcome: &ChatOutcome, sent: &[Value], known: &RefusedPictures) -> Vec<String> {
    if known.retries >= RETRIES || !outcome.rejected_by_provider() || !names_a_picture(outcome) {
        return Vec::new();
    }
    let sent: Vec<AgentMessage> = sent
        .iter()
        .filter_map(|message| serde_json::from_value(message.clone()).ok())
        .collect();
    let answered = sent
        .iter()
        .rposition(|message| {
            matches!(message, AgentMessage::Assistant(reply)
                if reply.stop_reason != StopReason::Error && reply.has_content())
        })
        .map_or(0, |at| at + 1);
    let new = digests(&sent[answered..], &known.pictures);
    if new.is_empty() {
        digests(&sent, &known.pictures)
    } else {
        new
    }
}

fn names_a_picture(outcome: &ChatOutcome) -> bool {
    let error = outcome.error.as_ref();
    [
        error.and_then(|error| error.detail.as_deref()),
        error.map(|error| error.message.as_str()),
        outcome.message.error_message.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::to_lowercase)
    .any(|text| PICTURE_WORDS.iter().any(|word| text.contains(word)))
}

/// Put [`MARKER`] in the place of every picture this turn left out, and of
/// those an earlier notice names for the turn's model. A notice speaks only of
/// what came before it.
pub fn leave_out(
    record: &TurnRecord,
    entries: &[LoadedEntry],
    messages: &mut [(String, AgentMessage)],
) {
    let told: Vec<(usize, HashSet<&str>)> = entries
        .iter()
        .enumerate()
        .filter_map(|(at, entry)| Some((at, entry.custom.as_ref()?)))
        .filter(|(_, custom)| {
            custom.custom_type == "notice"
                && custom.data["reason"] == LEFT_OUT
                && custom.data["model"] == record.options.model.as_str()
                && custom.data["provider"].as_str() == record.options.provider.as_deref()
        })
        .map(|(at, custom)| {
            let pictures = custom.data["pictures"].as_array().into_iter().flatten();
            (at, pictures.filter_map(Value::as_str).collect())
        })
        .collect();
    let now = &record.refused_pictures.pictures;
    if told.is_empty() && now.is_empty() {
        return;
    }
    let position: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(at, entry)| (entry.entry_id.as_str(), at))
        .collect();
    for (entry_id, message) in messages {
        let at = position.get(entry_id.as_str()).copied().unwrap_or(0);
        mark(message.content_mut(), &|digest| {
            now.iter().any(|refused| refused == digest)
                || told
                    .iter()
                    .any(|(notice, refused)| at < *notice && refused.contains(digest))
        });
    }
}

fn mark(blocks: &mut [ContentBlock], refused: &dyn Fn(&str) -> bool) {
    for block in blocks {
        match block {
            ContentBlock::Image { mime, data, .. } if refused(&digest(mime, data)) => {
                *block = ContentBlock::text(MARKER);
            }
            ContentBlock::FunctionResult { content, .. } => mark(content, refused),
            _ => {}
        }
    }
}

/// The notice that says what was left out and keeps it for later turns.
pub fn notice(record: &TurnRecord) -> Value {
    let who = record
        .options
        .provider
        .as_deref()
        .unwrap_or("the model's provider");
    let message = match record.refused_pictures.pictures.len() {
        1 => format!("One picture was left out: {who} could not read it. The rest was sent."),
        many => {
            format!("{many} pictures were left out: {who} could not read them. The rest was sent.")
        }
    };
    json!({
        "reason": LEFT_OUT,
        "message": message,
        "tone": "warn",
        "model": record.options.model,
        "provider": record.options.provider,
        "pictures": record.refused_pictures.pictures,
    })
}

/// The pictures in `messages`, each once, without the `known` ones.
fn digests(messages: &[AgentMessage], known: &[String]) -> Vec<String> {
    fn collect(blocks: &[ContentBlock], out: &mut Vec<String>) {
        for block in blocks {
            match block {
                ContentBlock::Image { mime, data, .. } => {
                    let digest = digest(mime, data);
                    if !out.contains(&digest) {
                        out.push(digest);
                    }
                }
                ContentBlock::FunctionResult { content, .. } => collect(content, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for message in messages {
        collect(message.content(), &mut out);
    }
    out.retain(|digest| !known.contains(digest));
    out
}

fn digest(mime: &str, data: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(mime.as_bytes());
    hasher.update([0]);
    hasher.update(data.as_bytes());
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(outcome: &ChatOutcome, sent: &[Value]) -> Vec<String> {
        super::refused(outcome, sent, &RefusedPictures::default())
    }

    fn picture(data: &str) -> Value {
        json!({ "type": "image", "mime": "image/png", "data": data })
    }

    fn user(content: Value) -> Value {
        json!({ "role": "user", "timestamp": 1, "content": content })
    }

    fn reply(text: &str, stop_reason: &str) -> Value {
        json!({ "role": "assistant", "timestamp": 1, "model": "m",
            "provider": "p", "stop_reason": stop_reason,
            "content": [{ "type": "text", "text": text }] })
    }

    fn outcome(detail: &str) -> ChatOutcome {
        let message = serde_json::from_value(json!({ "role": "assistant", "timestamp": 1,
            "model": "m", "provider": "p", "stop_reason": "error", "content": [] }))
        .unwrap();
        ChatOutcome {
            generation_id: None,
            message,
            ok: false,
            stop_reason: Some(StopReason::Error),
            error: Some(crate::clients::router::ChatError {
                code: Some("router/provider_rejected".into()),
                message: "Provider \"p\" rejected this request.".into(),
                detail: Some(detail.into()),
                kind: Some(crate::types::event::ErrorKind::Permanent),
                retryable: Some(false),
                error_details: None,
            }),
            streamed: false,
            retried_usage: None,
        }
    }

    #[test]
    fn only_a_refusal_over_a_picture_leaves_one_out() {
        let sent = [user(json!([picture("A")]))];
        for detail in [
            "messages.0.content.0.image.source.base64.data: Could not process image",
            "Image does not match the provided media type image/png",
            "You uploaded an unsupported image.",
            "Unsupported MIME type",
        ] {
            assert_eq!(refused(&outcome(detail), &sent).len(), 1, "{detail}");
        }
        assert!(refused(&outcome("credit balance is too low"), &sent).is_empty());

        // A keepalive before the refusal changes nothing, a word of a reply does.
        let mut slow = outcome("Could not process image");
        slow.streamed = true;
        assert_eq!(refused(&slow, &sent).len(), 1);
        slow.message.content = vec![ContentBlock::text("I see")];
        assert!(refused(&slow, &sent).is_empty());
    }

    #[test]
    fn a_picture_an_earlier_reply_followed_stays() {
        let sent = [
            user(json!([picture("good")])),
            reply("I see it.", "end"),
            user(json!([picture("bad")])),
            reply("", "error"),
            user(json!([{ "type": "text", "text": "and now?" }])),
        ];
        assert_eq!(
            refused(&outcome("Could not process image"), &sent),
            [digest("image/png", "bad")]
        );
    }

    #[test]
    fn with_no_new_picture_every_picture_goes() {
        let sent = [
            user(json!([picture("one"), picture("two"), picture("one")])),
            reply("I see them.", "end"),
            user(json!([{ "type": "text", "text": "again" }])),
        ];
        assert_eq!(
            refused(&outcome("Could not process image"), &sent),
            [digest("image/png", "one"), digest("image/png", "two")]
        );
        assert!(refused(&outcome("Could not process image"), &sent[2..]).is_empty());
    }

    /// A hook that adds a picture to every request does not loop the step.
    #[test]
    fn a_step_is_asked_again_at_most_twice() {
        let outcome = outcome("Could not process image");
        let mut known = RefusedPictures::default();
        for (try_, asked_again) in [(1, true), (2, true), (3, false)] {
            let sent = [user(json!([picture(&format!("shot {try_}"))]))];
            let pictures = super::refused(&outcome, &sent, &known);
            assert_eq!(!pictures.is_empty(), asked_again, "try {try_}");
            known.add(pictures);
        }

        let sent = [user(json!([picture("one")]))];
        let known = RefusedPictures {
            pictures: refused(&outcome, &sent),
            retries: 1,
        };
        assert!(super::refused(&outcome, &sent, &known).is_empty());
    }
}
