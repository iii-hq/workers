//! A picture the provider refuses is left out, and the turn goes on.
//!
//! A damaged picture, or one whose bytes are not what its type says, stays in
//! the transcript and goes out with every later message, so one refusal would
//! be every later turn's refusal too. When a refusal names a picture:
//!
//! 1. The pictures the provider has not taken before (those after the last
//!    reply) are left out and the step is asked again, uncounted. When there
//!    are none, or that was refused too, every picture in the request is. At
//!    most [`RETRIES`] times, and as often again once the provider refused the
//!    turn's JSON schema, which it does at most once.
//! 2. Once a reply comes, a `notice` ([`LEFT_OUT`]) tells the person and keeps
//!    the pictures' digests, so later requests to that model go without them.
//!    Another model gets them: it may well read them. So does this one when
//!    the picture is sent again after the notice.
//!
//! No provider names such an error, and why it refused is its own to say: the
//! picture is damaged, too large, one too many, or the model takes none. The
//! chat can go on without it either way, so the notice has the provider's
//! words, and nothing here says more than that it refused.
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
const MARKER: &str =
    "[picture left out: the model's provider refused a request with it; if it matters, say so]";

/// What providers call a picture in a refusal, lowercased.
const PICTURE_WORDS: [&str; 5] = ["image", "picture", "media_type", "media type", "mime type"];

/// How much of a refusal the notice has, in characters.
const REASON_CHARS: usize = 300;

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
    /// A refused request came with its usage, so the daily ledger has counted
    /// the turn's start ([`crate::usage_daily::record_generation`]).
    #[serde(default)]
    pub counted: bool,
    /// What the provider said, the first time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl RefusedPictures {
    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }

    pub fn add(&mut self, pictures: Vec<String>, outcome: &ChatOutcome) {
        self.pictures.extend(pictures);
        self.retries += 1;
        self.counted |= outcome.message.usage.is_some();
        self.reason = self.reason.take().or_else(|| reason(outcome));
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
    if new.is_empty() || known.retries > 0 {
        digests(&sent, &known.pictures)
    } else {
        new
    }
}

/// What `outcome` says went wrong, the provider's own words first.
fn said(outcome: &ChatOutcome) -> impl Iterator<Item = &str> {
    let error = outcome.error.as_ref();
    [
        error.and_then(|error| error.detail.as_deref()),
        error.map(|error| error.message.as_str()),
        outcome.message.error_message.as_deref(),
    ]
    .into_iter()
    .flatten()
}

fn speaks_of_a_picture(text: &str) -> bool {
    let text = text.to_lowercase();
    PICTURE_WORDS.iter().any(|word| text.contains(word))
}

fn names_a_picture(outcome: &ChatOutcome) -> bool {
    said(outcome).any(speaks_of_a_picture)
}

/// The refusal for the notice: on one line, and not all of a long one.
fn reason(outcome: &ChatOutcome) -> Option<String> {
    let text = said(outcome).find(|text| speaks_of_a_picture(text))?;
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(match line.char_indices().nth(REASON_CHARS) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    })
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
                // A turn that names no provider gets the model's own.
                && record
                    .options
                    .provider
                    .as_deref()
                    .is_none_or(|provider| custom.data["provider"] == provider)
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

/// Put [`MARKER`] in the place of every `known` picture in `messages`, a
/// request's: a hook adds its messages after [`leave_out`]. Whether there was
/// one.
pub fn leave_out_of_request(known: &RefusedPictures, messages: &mut [Value]) -> bool {
    fn mark(content: &mut Value, refused: &[String]) -> bool {
        let mut marked = false;
        for block in content.as_array_mut().into_iter().flatten() {
            let text = |key: &str| block[key].as_str().unwrap_or_default();
            if block["type"] == "image" && refused.contains(&digest(text("mime"), text("data"))) {
                *block = json!({ "type": "text", "text": MARKER });
                marked = true;
            } else if block["type"] == "function_result" {
                marked |= mark(&mut block["content"], refused);
            }
        }
        marked
    }
    if known.is_empty() {
        return false;
    }
    let mut marked = false;
    for message in messages {
        marked |= mark(&mut message["content"], &known.pictures);
    }
    marked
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
/// `answered` is the provider the reply came from.
pub fn notice(record: &TurnRecord, answered: &str) -> Value {
    let named = Some(answered).filter(|provider| !provider.is_empty());
    let provider = record.options.provider.as_deref().or(named);
    let who = provider.unwrap_or("the model's provider");
    let left_out = match record.refused_pictures.pictures.len() {
        1 => "One picture was left out, and the rest was sent".to_string(),
        many => format!("{many} pictures were left out, and the rest was sent"),
    };
    let message = match &record.refused_pictures.reason {
        Some(reason) => format!("{left_out}: {who} refused the request. It said: {reason}"),
        None => format!("{left_out}: {who} refused the request."),
    };
    json!({
        "reason": LEFT_OUT,
        "message": message,
        "tone": "warn",
        "model": record.options.model,
        "provider": provider,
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

    /// A hook adds the same picture to the request that goes out again.
    #[test]
    fn a_request_loses_the_pictures_it_was_refused_over() {
        let nested = json!([{ "type": "function_result", "content": [picture("bad")] }]);
        let mut sent = [
            user(json!("words")),
            user(json!([picture("bad"), picture("good")])),
            user(nested),
        ];
        let before = sent.clone();
        let mut known = RefusedPictures::default();
        assert!(!leave_out_of_request(&known, &mut sent));
        assert_eq!(sent, before);
        let mut counted = outcome("Could not process image");
        counted.message.usage = Some(Default::default());
        known.add(vec![digest("image/png", "bad")], &counted);
        assert!(leave_out_of_request(&known, &mut sent));
        let marker = json!({ "type": "text", "text": MARKER });
        assert_eq!(sent[0], before[0]);
        assert_eq!(sent[1]["content"], json!([marker, picture("good")]));
        assert_eq!(sent[2]["content"][0]["content"], json!([marker]));
        assert!(!leave_out_of_request(&known, &mut sent));
        known.add(Vec::new(), &outcome("Image is too large"));
        assert!(known.counted, "one counted attempt is enough");
        assert_eq!(known.reason.as_deref(), Some("Could not process image"));
    }

    /// A refusal over how many or how large they are, or by a model that takes
    /// none, is told as what it is.
    #[test]
    fn the_notice_has_the_providers_own_words() {
        for (detail, reason) in [
            ("Too many images: at most 20", "Too many images: at most 20"),
            (
                "image exceeds 5 MB\n  maximum",
                "image exceeds 5 MB maximum",
            ),
            (
                "This model does not support image input.",
                "This model does not support image input.",
            ),
        ] {
            assert_eq!(super::reason(&outcome(detail)).as_deref(), Some(reason));
        }
        let long = super::reason(&outcome(&format!("image {}", "é".repeat(900)))).unwrap();
        assert_eq!(long.chars().count(), REASON_CHARS + 1, "{long}");
        // Not the router's sentence, which says nothing of a picture.
        assert_eq!(super::reason(&outcome("credit balance is too low")), None);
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
            known.add(pictures, &outcome);
        }

        let sent = [user(json!([picture("one")]))];
        let known = RefusedPictures {
            pictures: refused(&outcome, &sent),
            retries: 1,
            ..Default::default()
        };
        assert!(super::refused(&outcome, &sent, &known).is_empty());

        // The second time none stays, also when a new one came in between.
        let sent = [
            user(json!([picture("old")])),
            reply("I see it.", "end"),
            user(json!([picture("one"), picture("queued")])),
        ];
        assert_eq!(
            super::refused(&outcome, &sent, &known),
            [digest("image/png", "old"), digest("image/png", "queued")]
        );
    }
}
