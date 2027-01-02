//! From what somebody calls an item to its key: a place by its name, and a worker
//! by its own name, by the prefix of its functions, or by the key itself.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::dashboard::bus::{Bus, Outgoing};
use crate::dashboard::kinds::dice;
use crate::dashboard::records::TIMEOUT;
use crate::dashboard::refusal::{
    NO_PAGE, Refusal, STATE_UNAVAILABLE, UNKNOWN_WORKER, bad_op, joined, quoted,
};
use crate::dashboard::words::unquoted;
use crate::sidebar::list::{CHAT, DASHBOARD};

/// How the key of a worker's page begins. Its functions' prefix follows.
pub const WORKER: &str = "worker:";
/// The function that a worker with a page has.
const NATIVE_UI: &str = "::native-ui";
/// The Dashboard's name of before.
const HOME: &str = "home";
const SETTINGS: &str = "settings";
/// The places that are always there.
const OWN: [&str; 4] = [CHAT, DASHBOARD, "agents", "workers"];
/// The places that a worker of the same name feeds. Each goes by its name and
/// never as a worker, so nothing stands on the bar twice.
const FED: [&str; 3] = ["ide", "tmux", "storage"];
/// Characters of a worker's prefix, as the apps read it.
const MAX_NS: usize = 64;
/// Characters of somebody's words in a sentence.
pub const MAX_SAID: usize = 80;
/// The names that are said to be near.
const NEAR: usize = 3;

struct Page {
    ns: String,
    worker: Option<String>,
}

/// What the engine has, as far as the bar asks.
#[derive(Default)]
pub struct Names {
    /// The workers with a page.
    pages: Vec<Page>,
    /// Every prefix of functions, and the name of every worker that has some.
    there: BTreeSet<String>,
}

fn is_ns(text: &str) -> bool {
    let plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let bytes = text.as_bytes();
    bytes.first().is_some_and(|first| plain(*first))
        && bytes.len() <= MAX_NS
        && bytes.iter().all(|c| plain(*c) || matches!(c, b'-' | b'_'))
}

/// The key of what has the prefix `ns`.
fn key_of(ns: &str) -> String {
    match FED.contains(&ns) {
        true => ns.to_string(),
        false => format!("{WORKER}{ns}"),
    }
}

fn is_key(said: &str) -> Option<Result<String, Refusal>> {
    let low = said.to_lowercase();
    if low == HOME {
        return Some(Ok(DASHBOARD.to_string()));
    }
    if OWN.iter().chain(&FED).any(|place| *place == low) {
        return Some(Ok(low));
    }
    if low == SETTINGS {
        return Some(Err(bad_op(
            "Settings is no item of the side bar: it always stands at its foot",
        )));
    }
    let ns = low.strip_prefix(WORKER)?;
    Some(match is_ns(ns) {
        true => Ok(key_of(ns)),
        false => Err(bad_op(format!(
            "\"{}\" is not the key of an item. A worker's is \"{WORKER}\" and the prefix of its functions: \"{WORKER}kanban\"",
            unquoted(said, MAX_SAID)
        ))),
    })
}

/// Whether `said` is a key as it is, or nothing that the engine would know more
/// of: it is not asked then.
pub fn is_exact(said: &str) -> bool {
    is_key(said.trim()).is_some()
}

/// The key of what is called `said`. `on_bar` says whether a key is on the bar:
/// one whose worker is away is still found there. Without `names`, the engine
/// could not be asked.
pub fn key(
    said: &str,
    on_bar: impl Fn(&str) -> bool,
    names: Option<&Names>,
) -> Result<String, Refusal> {
    let said = said.trim();
    if said.is_empty() {
        return Err(bad_op(
            "an item is \"chat\", \"dashboard\", \"ide\", \"tmux\", \"storage\", \"agents\", \"workers\", or a worker",
        ));
    }
    if let Some(key) = is_key(said) {
        return key;
    }
    let low = said.to_lowercase();
    let pages = names.map_or(&[][..], |names| &names.pages);
    let keys = pages.iter().filter(|page| {
        let worker = page.worker.as_ref();
        page.ns == low || worker.is_some_and(|worker| worker.to_lowercase() == low)
    });
    let keys: BTreeSet<String> = keys.map(|page| key_of(&page.ns)).collect();
    let mut keys = keys.into_iter();
    match (keys.next(), keys.len()) {
        (Some(one), 0) => return Ok(one),
        (Some(first), _) => {
            let all = [first].into_iter().chain(keys);
            return Err(bad_op(format!(
                "\"{}\" leads to {}: say which, by its key",
                unquoted(said, MAX_SAID),
                joined(all)
            )));
        }
        (None, _) => {}
    }
    let away = key_of(&low);
    if on_bar(&away) {
        return Ok(away);
    }
    Err(match names {
        Some(names) => names.missing(said),
        None => unread(),
    })
}

fn unread() -> Refusal {
    Refusal::new(
        STATE_UNAVAILABLE,
        "the engine does not say now which workers it has, so nobody can tell which of them is meant. Nothing was \
         changed: try again in a moment",
    )
}

/// Whether the engine has the page of `key`, which is to be added by somebody
/// who adds only what is there.
pub fn is_there(key: &str, names: Option<&Names>) -> Result<(), Refusal> {
    if OWN.contains(&key) {
        return Ok(());
    }
    let names = names.ok_or_else(unread)?;
    let there = match key.strip_prefix(WORKER) {
        Some(ns) => names.pages.iter().any(|page| page.ns == ns),
        None => names.there.contains(key),
    };
    match there {
        true => Ok(()),
        false => Err(names.missing(key.strip_prefix(WORKER).unwrap_or(key))),
    }
}

impl Names {
    /// Of the `functions` that the engine lists, the internal ones too.
    pub fn of(functions: &Value) -> Self {
        let mut names = Self::default();
        for row in functions.as_array().into_iter().flatten() {
            let Some(id) = row["function_id"].as_str() else {
                continue;
            };
            let worker = row["worker_name"].as_str().filter(|name| !name.is_empty());
            let Some((ns, _)) = id.split_once("::") else {
                continue;
            };
            names.there.insert(ns.to_lowercase());
            names.there.extend(worker.map(str::to_lowercase));
            // Some workers only draw in the Chat or on the Dashboard, and the
            // widgets that agents write have no page either.
            let app = &row["metadata"]["native_ui"]["app"];
            let page = id.strip_suffix(NATIVE_UI).filter(|ns| is_ns(ns));
            if let Some(ns) = page.filter(|_| app.is_object()) {
                names.pages.push(Page {
                    ns: ns.to_string(),
                    worker: worker.map(str::to_string),
                });
            }
        }
        names
    }

    /// As the engine has them now.
    pub async fn read(bus: &dyn Bus) -> Option<Self> {
        let all = json!({ "include_internal": true });
        let list = Outgoing::new("engine::functions::list", all, TIMEOUT);
        let answer = bus.call(list).await;
        let answer = answer.inspect_err(
            |error| tracing::warn!(%error, "the engine does not say which workers it has"),
        );
        let answer = answer.ok()?;
        // An answer that is no list says nothing about what there is.
        let functions = &answer["functions"];
        functions.is_array().then(|| Self::of(functions))
    }

    /// Why `said` is no page: its worker has none, or there is no such worker.
    fn missing(&self, said: &str) -> Refusal {
        let named = unquoted(said, MAX_SAID);
        if self.there.contains(&said.to_lowercase()) {
            let message = format!(
                "\"{named}\" has no page in the iii app, so there is nothing to put on the side bar"
            );
            return Refusal::new(NO_PAGE, message);
        }
        let near = match self.nearest(said) {
            near if near.is_empty() => "No worker of it has a page in the iii app".to_string(),
            near => format!(
                "The nearest with a page are {}",
                quoted(near.iter().map(String::as_str))
            ),
        };
        let message = format!(
            "no worker of this engine is called \"{named}\". {near}. One that is not installed has to be added first"
        );
        Refusal::new(UNKNOWN_WORKER, message)
    }

    /// The prefixes of the pages that are spelt most like `said`, or whose
    /// worker's name is.
    fn nearest(&self, said: &str) -> Vec<String> {
        let mut near: BTreeMap<&str, f64> = BTreeMap::new();
        for page in &self.pages {
            let worker = page.worker.as_deref().unwrap_or_default();
            let like = dice(said, &page.ns).max(dice(said, worker));
            let best = near.entry(&page.ns).or_default();
            *best = best.max(like);
        }
        let mut near: Vec<_> = near.into_iter().collect();
        near.sort_by(|a, b| b.1.total_cmp(&a.1));
        let near = near.into_iter().take(NEAR);
        near.map(|(ns, _)| ns.to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dashboard::refusal::BAD_OP;

    /// The functions of an engine, as `engine::functions::list` has them.
    fn engine() -> Names {
        let page = |ns: &str, worker: &str| {
            json!({
                "function_id": format!("{ns}::native-ui"), "worker_name": worker,
                "metadata": { "internal": true, "native_ui": { "v": 1, "app": { "title": ns } } },
            })
        };
        let plain = |id: &str, worker: &str| json!({ "function_id": id, "worker_name": worker });
        // Messages for the Chat, and the widgets that agents write.
        let no_page = |id: &str, worker: &str| {
            json!({
                "function_id": id, "worker_name": worker,
                "metadata": { "native_ui": { "v": 1, "messages": [] } },
            })
        };
        Names::of(&json!([
            page("kanban", "kanban"),
            page("orders", "acme-shop"),
            page("stock", "acme-shop"),
            page("boards", "Lab"),
            // The worker of one has the prefix of the other for its name.
            page("sales", "reports"),
            page("reports", "numbers"),
            page("storage", "storage"),
            page("ide", "acme-ide"),
            page("Bad Name", "bad"),
            plain("kanban::ticket::list", "kanban"),
            plain("queue::list", "queue"),
            no_page("queue::native-ui", "queue"),
            no_page("widget::native-ui", "cockpit"),
            plain("cockpit::open", "cockpit"),
            plain("mail::send", "post-office"),
            plain("oddly-named", "odd"),
            json!(7),
        ]))
    }

    fn of(said: &str) -> Result<String, Refusal> {
        key(said, |key| key == "worker:away", Some(&engine()))
    }

    #[test]
    fn a_place_or_a_worker_is_found_by_what_people_call_it() {
        for (said, is) in [
            ("chat", "chat"),
            (" Dashboard ", "dashboard"),
            // The Dashboard's name of before, which the apps keep.
            ("home", "dashboard"),
            ("workers", "workers"),
            ("agents", "agents"),
            ("tmux", "tmux"),
            // What is a place is never there as a worker too.
            ("worker:storage", "storage"),
            ("worker:ide", "ide"),
            ("acme-ide", "ide"),
            ("worker:kanban", "worker:kanban"),
            ("kanban", "worker:kanban"),
            ("Kanban", "worker:kanban"),
            ("lab", "worker:boards"),
            ("boards", "worker:boards"),
            ("orders", "worker:orders"),
            ("numbers", "worker:reports"),
            ("sales", "worker:sales"),
            // Its worker is away, and it stands on the bar.
            ("away", "worker:away"),
        ] {
            assert_eq!(of(said).as_deref(), Ok(is), "{said}");
        }
    }

    #[test]
    fn what_leads_nowhere_or_to_two_is_refused_with_what_to_say() {
        for (said, code, words) in [
            (
                "acme-shop",
                BAD_OP,
                "leads to worker:orders and worker:stock",
            ),
            (
                "reports",
                BAD_OP,
                "leads to worker:reports and worker:sales",
            ),
            ("settings", BAD_OP, "stands at its foot"),
            ("worker:", BAD_OP, "\"worker:kanban\""),
            ("worker:two words", BAD_OP, "the prefix of its functions"),
            ("", BAD_OP, "\"dashboard\""),
            ("queue", NO_PAGE, "has no page in the iii app"),
            ("cockpit", NO_PAGE, "\"cockpit\" has no page"),
            ("widget", NO_PAGE, "has no page"),
            ("post-office", NO_PAGE, "has no page"),
            (
                "kanbam",
                UNKNOWN_WORKER,
                "The nearest with a page are \"kanban\", ",
            ),
            (
                "acme-shoes",
                UNKNOWN_WORKER,
                "are \"orders\", \"stock\" and ",
            ),
            ("bad name", NO_PAGE, "has no page in the iii app"),
        ] {
            let refused = of(said).unwrap_err();
            assert_eq!(refused.code, code, "{said}: {}", refused.message);
            assert!(refused.message.contains(words), "{}", refused.message);
        }
        let empty = key("kanban", |_| false, Some(&Names::default())).unwrap_err();
        assert_eq!(empty.code, UNKNOWN_WORKER);
        assert!(empty.message.contains("No worker of it has a page"));
    }

    #[test]
    fn an_agent_adds_what_the_engine_has() {
        let engine = engine();
        for there in [
            "chat",
            "dashboard",
            "agents",
            "workers",
            "storage",
            "worker:kanban",
        ] {
            assert_eq!(is_there(there, Some(&engine)), Ok(()), "{there}");
        }
        for (key, code) in [
            ("tmux", UNKNOWN_WORKER),
            ("worker:away", UNKNOWN_WORKER),
            ("worker:queue", NO_PAGE),
            ("worker:widget", NO_PAGE),
        ] {
            let refused = is_there(key, Some(&engine)).unwrap_err();
            assert_eq!(refused.code, code, "{key}: {}", refused.message);
        }
    }

    /// An engine that does not say which workers it has is no engine without any.
    #[test]
    fn what_the_engine_does_not_say_is_not_guessed() {
        let on_bar = |key: &str| key == "worker:kanban";
        for (said, is) in [
            ("chat", "chat"),
            ("worker:cron", "worker:cron"),
            ("kanban", "worker:kanban"),
        ] {
            assert_eq!(key(said, on_bar, None).as_deref(), Ok(is));
        }
        for refused in [
            key("cron", on_bar, None).map(|_| ()),
            is_there("worker:cron", None),
            is_there("tmux", None),
        ] {
            let refused = refused.unwrap_err();
            assert_eq!(refused.code, STATE_UNAVAILABLE);
            assert!(refused.message.contains("try again"), "{}", refused.message);
        }
        assert_eq!(is_there("workers", None), Ok(()));
        for (said, exact) in [
            ("home", true),
            ("settings", true),
            ("worker:x y", true),
            ("kanban", false),
        ] {
            assert_eq!(is_exact(said), exact, "{said}");
        }
    }
}
