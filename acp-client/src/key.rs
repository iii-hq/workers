//! The key of an agent of iii's own, whose program can't keep one: it is in
//! iii's `secrets` worker, encrypted, with this worker as its only reader. It
//! is read for each process of the agent, handed over on that process's
//! standard input, and never written anywhere else.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

use crate::config::AgentEntry;
use crate::describe::WORKER;
use crate::host::Host;

/// The sign-in method that takes a key, in `_meta` under this name too. The
/// answer to a sign-in in a browser has the new key in the same place.
const METHOD: &str = "api-key";
const TIMEOUT_MS: u64 = 10_000;
/// How long the key is waited for when the `secrets` worker isn't there: it
/// can start after this one.
const STARTS_WITHIN: Duration = Duration::from_secs(5);

/// Where an agent's key is, and who made it.
#[derive(Debug, PartialEq)]
pub struct Kept {
    /// Its name in the `secrets` worker.
    pub secret: &'static str,
    pub maker: &'static str,
    /// Where a person sees and deletes the maker's keys.
    pub page: &'static str,
}

#[derive(Clone, PartialEq)]
pub struct Key(String);

/// Never the key itself.
impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key")
    }
}

impl Key {
    /// The key an agent answered its sign-in with.
    pub(crate) fn of_answer(answer: &Value) -> Option<Key> {
        let key = answer["_meta"][METHOD]["apiKey"].as_str()?;
        (!key.is_empty()).then(|| Key(key.to_string()))
    }

    /// What hands it over: the params of `authenticate`.
    pub(crate) fn handed_over(&self) -> Value {
        json!({"methodId": METHOD, "_meta": {METHOD: {"apiKey": self.0}}})
    }

    #[cfg(test)]
    pub(crate) fn made_up(key: &str) -> Key {
        Key(key.into())
    }
}

/// Why the `secrets` worker didn't do it. Its own message isn't kept, only
/// the code.
#[derive(Debug, PartialEq)]
enum Refusal {
    NoWorker,
    NoSecret,
    Code(String),
}

impl Refusal {
    fn of(error: &str) -> Refusal {
        let code = error.strip_prefix("remote error (");
        let code = code.and_then(|rest| Some(rest.split_once(')')?.0));
        let plain = |code: &&str| code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        match code.filter(plain) {
            Some("function_not_found") => Refusal::NoWorker,
            Some("SECRET_NOT_FOUND") => Refusal::NoSecret,
            Some(code) => Refusal::Code(code.into()),
            None => Refusal::Code("no answer".into()),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NoWorker => f.write_str("the worker isn't running"),
            Refusal::NoSecret => f.write_str("it isn't there"),
            Refusal::Code(code) => f.write_str(code),
        }
    }
}

async fn ask(host: &dyn Host, function: &str, payload: Value) -> Result<Value, Refusal> {
    let answer = host.call(function, payload, TIMEOUT_MS).await;
    answer.map_err(|error| Refusal::of(&error))
}

impl Kept {
    /// The key; none before a sign-in. The error is for the person.
    pub(crate) async fn read(&self, host: &dyn Host) -> Result<Option<Key>, String> {
        let reference = format!("secret://{}", self.secret);
        let until = Instant::now() + STARTS_WITHIN;
        let said = loop {
            let said = ask(host, "secrets::resolve", json!({"ref": reference})).await;
            if said != Err(Refusal::NoWorker) || Instant::now() >= until {
                break said;
            }
            sleep(Duration::from_millis(500)).await;
        };
        let said = match said {
            Ok(answer) => answer["value"].as_str().map(|key| Key(key.to_string())),
            Err(Refusal::NoSecret) => return Ok(None),
            Err(Refusal::NoWorker) => {
                return Err("iii's secrets worker, which has its key, isn't running.".into());
            }
            Err(why) => {
                return Err(format!("iii's secrets worker didn't give its key ({why})."));
            }
        };
        let none = || "iii's secrets worker answered without its key.".to_string();
        said.map(Some).ok_or_else(none)
    }

    /// Whether a new key could be kept: asked before a person signs in. The
    /// error is for the person.
    pub(crate) async fn can_keep(&self, host: &dyn Host, name: &str) -> Result<(), String> {
        let status = match ask(host, "secrets::status", json!({})).await {
            Ok(status) => status,
            Err(Refusal::NoWorker) => {
                return Err(format!(
                    "{name} keeps its sign-in in iii's secrets worker, and that isn't running. Add the worker `secrets`, then sign in."
                ));
            }
            Err(why) => {
                return Err(format!(
                    "iii's secrets worker can't keep a key now ({why})."
                ));
            }
        };
        let vault = &status["key"];
        // Before the first secret there is no master key yet, which is fine.
        if vault["ok"] != true && vault["reason"] != "no_master_key" {
            let why = vault["reason"].as_str().unwrap_or("its master key");
            return Err(format!(
                "iii's secrets worker can't keep a key now ({why})."
            ));
        }
        match self.is_ours(host).await {
            Ok(Some(false)) => Err(format!(
                "iii's secrets hold a {} that other workers may read too, or that isn't for {WORKER}. Delete it there, then sign in.",
                self.secret
            )),
            Ok(_) => Ok(()),
            Err(why) => Err(format!("iii's secrets worker can't be asked now ({why}).")),
        }
    }

    /// Whether this worker alone may read the secret; none when there is none.
    async fn is_ours(&self, host: &dyn Host) -> Result<Option<bool>, Refusal> {
        let secret = ask(host, "secrets::get", json!({"name": self.secret})).await?;
        Ok((!secret.is_null()).then(|| secret["consumers"] == json!([WORKER])))
    }

    /// Keeps `key` in place of the one before. The error is for the person.
    pub(crate) async fn keep(&self, host: &dyn Host, key: &Key) -> Result<(), String> {
        // Once more where somebody changed it between the two calls.
        for _ in 0..2 {
            let before = self.read(host).await?;
            let payload = json!({
                "name": self.secret,
                "expected": before.map(|key| key.0),
                "value": key.0,
                "consumers": [WORKER],
            });
            let why = match ask(host, "secrets::compare-and-set", payload).await {
                Ok(answer) if answer["swapped"] == true => return Ok(()),
                Ok(_) => continue,
                Err(why) => why,
            };
            // It may have taken it, and only its answer got lost.
            return match self.read(host).await {
                Ok(Some(there)) if there == *key => Ok(()),
                _ => Err(format!("iii's secrets worker didn't take it ({why}).")),
            };
        }
        Err("The key changed in iii's secrets at the same time.".into())
    }

    /// Deletes the key; one that is gone already is fine. The error is for the
    /// person.
    pub(crate) async fn forget(&self, host: &dyn Host) -> Result<(), String> {
        let gone = async {
            // The worker refuses to delete what isn't there, as it does what isn't ours.
            if self.is_ours(host).await?.is_none() {
                return Ok(());
            }
            ask(host, "secrets::delete", json!({"name": self.secret})).await?;
            Ok::<(), Refusal>(())
        };
        match gone.await {
            Ok(()) | Err(Refusal::NoSecret) => Ok(()),
            Err(why) => Err(format!(
                "iii's secrets worker didn't delete its key ({why})."
            )),
        }
    }

    /// What a person should know after a sign-out.
    pub(crate) fn still_valid(&self) -> String {
        format!(
            "The key stays valid at {} until it runs out, or until you delete it on {}.",
            self.maker, self.page
        )
    }
}

impl AgentEntry {
    /// Where the agent's key is, for one of iii's own that needs it.
    pub(crate) fn kept_key(&self) -> Option<&'static Kept> {
        self.installed.as_ref()?.adapter.as_ref()?.key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_never_shows_in_debug_output() {
        let key = Key::made_up("crsr_made_up");
        assert_eq!(format!("{:?}", Some(&key)), "Some(Key)");
    }

    #[test]
    fn only_the_code_of_a_refusal_is_told() {
        let told = |error: &str| Refusal::of(error).to_string();
        assert_eq!(
            Refusal::of("remote error (function_not_found): Function secrets::get not found"),
            Refusal::NoWorker
        );
        assert_eq!(
            told("remote error (VAULT_ERROR): crsr_made_up"),
            "VAULT_ERROR"
        );
        assert_eq!(told("remote error (crsr made-up): x"), "no answer");
        assert_eq!(told("invocation timed out"), "no answer");
    }

    #[test]
    fn a_key_is_read_from_where_it_is_handed_over() {
        let key = Key::made_up("crsr_made_up");
        assert!(Key::of_answer(&key.handed_over()) == Some(key));
        for none in [
            json!({}),
            json!(null),
            json!({"_meta": {"api-key": {"apiKey": ""}}}),
        ] {
            assert!(Key::of_answer(&none).is_none());
        }
    }
}
