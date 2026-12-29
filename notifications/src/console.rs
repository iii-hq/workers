//! Whether a call came through the console: a token that the console's server
//! puts on it ([`iii_console_token`]). It says that and nothing more.

use std::fmt;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;

/// As a call brings it. It is looked at once and goes no further: not into a
/// log, not into what is stored, not into a refusal.
#[derive(Clone, Default, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Presented(Option<String>);

impl fmt::Debug for Presented {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Some(_) => "a token",
            None => "no token",
        })
    }
}

/// Where the token that counts is read.
#[derive(Clone)]
pub struct Console(Arc<dyn Fn() -> Option<String> + Send + Sync>);

impl Console {
    pub fn new(token: impl Fn() -> Option<String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(token))
    }

    /// Without a token of ours, or without one on the call: no.
    pub fn sent(&self, presented: Presented) -> bool {
        let Some(presented) = presented.0 else {
            return false;
        };
        let same = (self.0)().is_some_and(|token| iii_console_token::same(&token, &presented));
        if !same {
            tracing::warn!("a call brought a console token that is not this worker's");
        }
        same
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_shown_nowhere() {
        let token = "0123456789abcdef".repeat(4);
        let presented: Presented = serde_json::from_value(token.clone().into()).unwrap();
        assert!(!format!("{presented:?}").contains(&token[..8]));
        let wrong = serde_json::from_value::<Presented>(serde_json::json!({ "t": token }));
        assert!(!wrong.unwrap_err().to_string().contains(&token[..8]));
    }

    #[test]
    fn only_the_right_one_counts() {
        let token = "0123456789abcdef".repeat(4);
        let of = |text: &str| Presented(Some(text.to_string()));
        let ours = token.clone();
        let console = Console::new(move || Some(ours.clone()));
        assert!(console.sent(of(&token)));
        assert!(!console.sent(of(&token.replace("f0", "f1"))));
        assert!(!console.sent(of("")) && !console.sent(Presented::default()));
        assert!(!Console::new(|| None).sent(of(&token)));
    }
}
