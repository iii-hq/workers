use crate::{CaptureDelay, CaptureWait, FunctionSpec};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU64;

/// Why the device refused, whether the SDK kept the code or put it in words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Refusal {
    /// The system asks the person first, and they haven't said yes.
    PermissionMissing,
    /// It can't be done while the device is locked. Nobody unlocks it from
    /// here.
    DeviceLocked,
    /// The system allows it only while the person has the app in front of
    /// them.
    AppNotInFront,
    /// The link isn't a web link. Whoever asked can give one, and the person
    /// can open the other themselves.
    LinkNotAllowed,
    /// The app rang as often as it does in a minute. The same call may ring
    /// later.
    TooMany,
    /// No picture fit and at least one check found nobody.
    NobodyThere,
    /// The person hasn't allowed uploads to this origin.
    UploadNotAllowed,
    /// [`CaptureDelay`] gives the wait if known. Otherwise a person must
    /// allow the photo on the device first.
    NotAllowedYet,
    /// The device took a picture but sent nothing. Don't ask again.
    WaitsForPerson,
    /// The device couldn't do it. A PUT whose answer was lost may have
    /// succeeded. Check the key with `storage::headObject` before asking again.
    NotAvailable,
}

/// What a caller reads from the SDK's code and message. Only a timed
/// NOT_ALLOWED_YET has a `retry_after_ms` field here.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ReadRefusal {
    Delay(CaptureDelay),
    Waiting(CaptureWait),
    Other { code: Refusal, message: String },
}

impl FunctionSpec {
    /// Read the two fields on the wire, before any formatting by the caller.
    /// An unrelated error must never be mistaken for permission to try again.
    pub fn read_refusal(&self, code: &str, message: &str) -> Option<ReadRefusal> {
        let (code, words) = if code == "invocation_failed" {
            message.split_once(": ")?
        } else {
            (code, message)
        };
        let code: Refusal = serde_json::from_value(code.into()).ok()?;
        if !self.refusals.contains(&code) {
            return None;
        }
        let (retry_after_ms, words) = match words.strip_prefix("retry_after_ms=") {
            Some(rest) if code == Refusal::NotAllowedYet => {
                let (digits, words) = rest.split_once(' ')?;
                if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                (Some(digits.parse::<NonZeroU64>().ok()?), words)
            }
            _ => (None, words),
        };
        if words.is_empty()
            || words.starts_with(char::is_whitespace)
            || words.contains("retry_after_ms")
        {
            return None;
        }
        let message = words.to_owned();
        Some(match code {
            Refusal::NotAllowedYet => ReadRefusal::Delay(CaptureDelay::NotAllowedYet {
                message,
                retry_after_ms,
            }),
            Refusal::WaitsForPerson => {
                ReadRefusal::Waiting(CaptureWait::WaitsForPerson { message })
            }
            _ => ReadRefusal::Other { code, message },
        })
    }
}
