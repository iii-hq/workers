//! What Home's chat may do: four lines that the person sets, and the table
//! that says which function is in which. The harness judges every call by the
//! lists made here, and asks this worker nothing while the chat runs.
//!
//! A function's name proves nothing, so the first three lines are exact ids:
//! one that is not here asks. The fourth is patterns, as what it holds back is
//! better asked about once too often.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum May {
    /// By itself.
    #[serde(rename = "self")]
    Itself,
    /// The person says yes first.
    #[serde(rename = "ask")]
    Ask,
    #[serde(rename = "never")]
    Never,
}

/// What the chat may do, line by line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Lines {
    /// Arrange Home.
    pub arrange: May,
    /// Read the engine.
    pub read: May,
    /// Act on the engine.
    pub act: May,
    /// Spend, delete, send out, and run what it writes: never "self".
    pub spend: May,
}

impl Default for Lines {
    fn default() -> Self {
        Self {
            arrange: May::Itself,
            read: May::Itself,
            act: May::Ask,
            spend: May::Ask,
        }
    }
}

const ARRANGE: [&str; 3] = ["home::apply", "home::undo", "home::show"];

/// Says what there is and changes nothing. Not here, and so asked about: what
/// is written in other chats and what the person has not sent there yet
/// (`session::list` and `session::get` give the draft), what a queue's messages
/// carry, logs and traces (they hold what every call was given), any file or
/// address of its choosing.
const READ: &[&str] = &[
    "home::get",
    "home::look",
    "home::widgets",
    // The engine, its workers and what they can do.
    "engine::functions::list",
    "engine::functions::info",
    "engine::workers::list",
    "engine::workers::info",
    "engine::observers::list",
    "engine::observers::get",
    "directory::search_functions",
    "directory::skills::list",
    "directory::skills::get",
    "directory::registry::workers::list",
    "directory::registry::workers::info",
    "configuration::list",
    "configuration::schema",
    "http::status",
    "ade::status",
    "tunnel::status",
    "compose::list",
    "compose::status",
    "compose::operation",
    "mesh::status",
    "mesh::nodes::list",
    "mesh::nodes::get",
    // What the chats are doing, not what they say.
    "session::mention::search",
    "session::mention::get",
    "session::sizes",
    "harness::status",
    "harness::projects::list",
    "harness::observers::list",
    "harness::accounts::list",
    "harness::accounts::usage::read",
    "harness::accounts::pins",
    "router::provider::list",
    "router::models::list",
    "router::models::get",
    "router::models::budget",
    "router::models::supports",
    "tmux::status",
    "tmux::sessions::list",
    "tmux::ports::list",
    "worktree::list",
    "worktree::get",
    "worktree::status",
    "vscode::instances::list",
    // Data.
    "state::get",
    "state::list",
    "state::list_keys",
    "state::entries",
    "state::scopes",
    "state::watchers",
    "queue::overview",
    "queue::topics",
    "queue::stats",
    "engine::queue::list_topics",
    "engine::queue::topic_stats",
    "engine::queue::dlq_topics",
    "storage::listBuckets",
    "storage::listObjects",
    "storage::headObject",
    "database::listDatabases",
    "database::listTables",
    "database::describeTable",
    "database::describeSchema",
    "database::health",
    // Time.
    "cron::schedules::list",
    "cron::schedules::get",
    "cron::schedules::fires",
    "cron::schedules::preview",
    "cron::runs::list",
    "workflow::list",
    "workflow::status",
    "eval::status",
    "eval::result",
    // Work.
    "github::info",
    "github::pending",
    "github::item",
    "github::pr::list",
    "github::pr::view",
    "github::pr::diff",
    "github::pr::files",
    "github::pr::checks",
    "github::pr::attention",
    "github::pr::watch-status",
    "github::pr::artifacts",
    "github::pr::artifact",
    "github::issue::list",
    "github::issue::view",
    "github::repo::list",
    "github::repo::view",
    "github::repo::recent",
    "github::repo::overview",
    "github::repo::choices",
    "github::run::list",
    "github::run::view",
    "github::run::failed-log",
    "github::workflow::list",
    "github::release::list",
    "github::release::view",
    "github::search::repos",
    "github::search::issues",
    "github::search::prs",
    "github::search::code",
    "github::setup::webhooks-status",
    "kanban::config::info",
    "kanban::board::get",
    "kanban::ticket::list",
    "kanban::ticket::get",
    "kanban::ticket::links",
    "kanban::project::list",
    "kanban::release::list",
    "kanban::comment::list",
    "kanban::activity::list",
    "kanban::agent::list",
    "canvas::list",
    "canvas::get",
    "canvas::find",
    "canvas::rounds::list",
    "canvas::rounds::get",
    "canvas::notes::list",
    "canvas::notes::read",
    "iii-cloud::status",
    "iii-cloud::alerts",
    "iii-cloud::handoffs",
    "iii-cloud::check::get",
    "iii-cloud::environments::options",
    "iii-cloud::version::changes",
    // Machines.
    "system::snapshot",
    "system::history",
    "system::volumes",
    "system::disks",
    "system::gpus",
    "system::interfaces",
    "system::sensors",
    "tailscale::status",
    "tailscale::version",
    "tailscale::ip",
    "tailscale::peers::list",
    "tailscale::dns::status",
    "tailscale::serve::list",
    "tailscale::exit-node::list",
    "tailscale::accounts::list",
    // Values in, values out.
    "fp::get",
    "fp::pick",
    "fp::omit",
    "fp::take",
    "fp::drop",
    "fp::map",
    "fp::filter",
    "fp::split",
    "fp::join",
    "fp::uniq",
    "fp::uniqBy",
    "fp::size",
    "fp::compact",
    "fp::nth",
    "fp::getOr",
    "fp::flatten",
    "fp::sortBy",
    "fp::reverse",
    "fp::sum",
    "fp::mean",
    "fp::min",
    "fp::max",
    "fp::groupBy",
    "fp::countBy",
];

/// Changes something on this engine that a person would not mind finding done
/// while they made coffee: it stops or puts off what goes on, or keeps what is
/// the person's own in order. What leaves the machine, is seen by others, costs
/// money, runs later or runs what somebody else wrote is in [`EACH_TIME`],
/// whatever its name.
const ACT: &[&str] = &[
    "cron::schedules::pause",
    "cron::schedules::skip",
    "harness::unobserve",
    "github::run::cancel",
    "github::pr::viewed",
    "github::pr::watch",
    "github::pr::unwatch",
];

/// Asked about at every call, with no "always".
const EACH_TIME: &[&str] = &[
    // Takes something away.
    "*delete*",
    "*Delete*",
    "*remove*",
    "*purge*",
    "*prune*",
    "*discard*",
    "*erase*",
    "*destroy*",
    "*clear*",
    "*::kill*",
    "*::rm",
    "*::reset",
    "compose::down",
    // Spends: a model, a service, a download.
    "router::chat",
    "router::complete",
    "router::talk",
    "router::speak",
    "router::embed",
    "router::transcribe*",
    "provider::*",
    "harness::spawn",
    "harness::run",
    "claude::run",
    "codex::run",
    "codex::start",
    "cursor::run",
    "devin::run",
    "devin::start",
    "devin::session::*",
    "devin::pr-review::trigger",
    "grok::run",
    "grok::start",
    "hermes::run",
    "hermes::start",
    "hermes::send",
    "opencode::run",
    "pi::run",
    "eval::start",
    "eval::reproduce",
    "sentinel::investigate*",
    "security-scan::request",
    "voice::models::download",
    "voice::call::*",
    "iii-cloud::connect",
    "iii-cloud::deploy",
    "iii-cloud::promote",
    "github::run::rerun",
    // A card moved to To do starts the agent it is for, whoever the call says
    // moved it; a comment wakes who works on it.
    "kanban::ticket::create",
    "kanban::ticket::update",
    "kanban::ticket::move",
    "kanban::ticket::restore",
    "kanban::comment::create",
    "kanban::question::answer",
    // Written as the person, for an agent to act on.
    "canvas::notes::add",
    "canvas::notes::send",
    "canvas::hand",
    // Goes out, is seen by others, or cannot be taken back.
    "github::pr::create",
    "github::pr::edit",
    "github::pr::ready",
    "github::pr::review",
    "github::pr::dismiss-review",
    "github::pr::reply",
    "github::pr::comment",
    "github::pr::merge",
    "github::pr::disable-auto-merge",
    "github::pr::revert",
    "github::issue::create",
    "github::issue::edit",
    "github::issue::comment",
    "github::issue::close",
    "github::issue::reopen",
    "email::send",
    "slack::chat::*",
    "slack::files::upload",
    "slack::notify",
    "slack::call",
    "telegram-bot::notify",
    "github::release::create",
    "storage::presign*",
    "tunnel::acquire",
    "tailscale::share",
    "tailscale::serve::add",
    "tailscale::file::send",
    // Runs what it is given, now or later: the card shows what that is. An
    // observer calls or wakes this chat at every event from then on, and a
    // redrive runs what the dead jobs name.
    "harness::observe",
    "queue::redrive*",
    "iii::queue::redrive*",
    "shell::exec*",
    "shell::run",
    "shell::pty::*",
    "shell::fs::write",
    "shell::fs::sed",
    "shell::fs::chmod",
    "shell::fs::mv",
    "code-runner::*",
    "sandbox-code-runner::*",
    "sandbox::*",
    "computer::*",
    "browser::*",
    "codex::shell",
    "tmux::install",
    "tmux::accounts::*",
    "tmux::sessions::create",
    "tmux::windows::*",
    "tmux::panes::*",
    "tmux::terminal::*",
    "voice::dictation::start",
    "fp::pipe",
    "fp::batch",
    "bridge.*",
    "cron::schedules::create",
    "cron::schedules::update",
    "cron::schedules::run",
    "cron::schedules::resume",
    "workflow::start",
    "workflow::resume",
    "queue::publish",
    "queue::enqueue",
    "queue::replace",
    "queue::define",
    "engine::queue::enqueue",
    "iii::durable::publish",
    "mesh::call",
    "mcp-client::*",
    "github::api",
    "github::exec",
    "github::workflow::run",
    "compose::add",
    "compose::*update",
    "ade::compose::*",
    // Shows secrets, or data by a query of its own.
    "configuration::get",
    "secrets::*",
    "database::query",
    "database::execute*",
    "database::*Transaction",
    "database::transaction*",
    "database::prepareStatement",
    "database::runStatement",
    "database::terminateQuery",
];

/// Never, whatever the lines say: what would change the lines, the chat or who
/// is asked, and what the iii app itself keeps from a chat.
const DENIED: &[&str] = &[
    "home::chat::*",
    "home::state::*",
    "home::import",
    "home::here",
    "home::on-*",
    "approval::*",
    "configuration::set",
    "configuration::register",
    "configuration::ensure",
    "configuration::migrate",
    // Another chat, or this one, with a policy of the caller's own.
    "harness::send",
    "harness::chat-settings::set",
    // The chats as they are written down.
    "session::store::*",
    "session::append*",
    "session::update-message",
    "session::set-meta",
    "session::patch-meta",
    // The microphone, and the person's account by the minute.
    "voice::talk::*",
    "shell::workspace::*",
];

/// The policy for the harness (`options.functions`). It says `ask` even when
/// nothing does: by it the policy stays with the chat, wherever the next
/// message is sent from.
///
/// `rev` is the choice's: a message sent under an earlier one, as each of a call
/// is, does not bring that one back.
pub fn policy(may: &Lines, rev: u64) -> Value {
    let (mut allow, mut ask) = (Vec::<&str>::new(), Vec::<&str>::new());
    let (mut ask_each, mut deny) = (Vec::<&str>::new(), DENIED.to_vec());
    let exact = [
        (may.arrange, &ARRANGE[..]),
        (may.read, READ),
        (may.act, ACT),
    ];
    for (may, functions) in exact {
        match may {
            May::Itself => allow.extend(functions),
            May::Ask => ask.extend(functions),
            May::Never => deny.extend(functions),
        }
    }
    match may.spend {
        May::Never => deny.extend(EACH_TIME),
        // It grants nothing by itself: `ask` has to reach it too.
        May::Itself | May::Ask => {
            ask_each.extend(EACH_TIME);
            ask.extend(EACH_TIME);
        }
    }
    // What nobody classified cannot be told from an act.
    if may.act != May::Never {
        ask = vec!["*"];
    }
    json!({ "allow": allow, "ask": ask, "ask_each": ask_each, "deny": deny, "rev": rev })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the harness matches a pattern of these: `*` is any text.
    fn covers(pattern: &str, id: &str) -> bool {
        let Some((start, rest)) = pattern.split_once('*') else {
            return pattern == id;
        };
        let Some(after) = id.strip_prefix(start) else {
            return false;
        };
        (0..=after.len())
            .filter(|at| after.is_char_boundary(*at))
            .any(|at| covers(rest, &after[at..]))
    }

    fn list(policy: &Value, key: &str) -> Vec<String> {
        serde_json::from_value(policy[key].clone()).unwrap()
    }

    /// What the harness makes of a call (`harness/src/policy.rs`, `verdict`).
    fn verdict(may: &Lines, id: &str) -> &'static str {
        let policy = policy(may, 1);
        let hit = |key: &str| list(&policy, key).iter().any(|pattern| covers(pattern, id));
        match () {
            () if hit("deny") => "never",
            () if !hit("allow") && !hit("ask") => "never",
            () if hit("ask_each") => "ask each time",
            () if hit("allow") => "self",
            () => "ask",
        }
    }

    fn lines(arrange: May, read: May, act: May, spend: May) -> Lines {
        Lines {
            arrange,
            read,
            act,
            spend,
        }
    }

    fn every_choice() -> Vec<Lines> {
        let each = [May::Itself, May::Ask, May::Never];
        let mut all = Vec::new();
        for arrange in each {
            for read in each {
                for act in each {
                    for spend in [May::Ask, May::Never] {
                        all.push(lines(arrange, read, act, spend));
                    }
                }
            }
        }
        all
    }

    #[test]
    fn a_function_is_in_one_line() {
        let exact: Vec<_> = ARRANGE.iter().chain(READ).chain(ACT).collect();
        for (at, id) in exact.iter().enumerate() {
            assert!(!id.contains('*') && id.contains("::"), "{id}");
            assert!(!exact[..at].contains(id), "{id} twice");
            for pattern in EACH_TIME.iter().chain(DENIED) {
                assert!(!covers(pattern, id), "{pattern} is about {id} too");
            }
        }
    }

    /// An older harness does not know the other two lists: what only they hold
    /// back is refused there, and never runs.
    #[test]
    fn what_asks_is_never_in_what_runs() {
        for may in every_choice() {
            let policy = policy(&may, 7);
            assert_eq!(policy["rev"], 7);
            let allow = list(&policy, "allow");
            assert!(allow.iter().all(|id| !id.contains('*')), "{allow:?}");
            for id in &allow {
                assert_eq!(verdict(&may, id), "self", "{id}");
            }
            // Without it the policy would not stay with the chat.
            assert!(policy["ask"].is_array());
        }
    }

    #[test]
    fn each_line_holds_what_it_says() {
        let as_it_comes = Lines::default();
        for (id, is) in [
            ("home::apply", "self"),
            ("home::look", "self"),
            ("session::mention::search", "self"),
            ("harness::status", "self"),
            ("queue::overview", "self"),
            ("github::run::cancel", "ask"),
            // Messages, drafts, payloads and logs: "always here" is offered.
            ("session::messages", "ask"),
            ("session::list", "ask"),
            ("session::get", "ask"),
            ("queue::dead", "ask"),
            ("queue::find", "ask"),
            ("queue::waiting", "ask"),
            ("engine::queue::dlq_messages", "ask"),
            ("iii-cloud::logs::lines", "ask"),
            ("web::fetch", "ask"),
            ("shop::refund", "ask"),
            ("email::send", "ask each time"),
            ("shell::exec", "ask each time"),
            ("shell::exec_bg", "ask each time"),
            ("fp::pipe", "ask each time"),
            ("cron::schedules::create", "ask each time"),
            ("cron::schedules::run", "ask each time"),
            ("queue::enqueue", "ask each time"),
            ("queue::redrive", "ask each time"),
            ("queue::redrive-messages", "ask each time"),
            ("iii::queue::redrive_message", "ask each time"),
            ("harness::observe", "ask each time"),
            ("github::pr::merge", "ask each time"),
            ("github::pr::comment", "ask each time"),
            ("github::issue::create", "ask each time"),
            ("github::run::rerun", "ask each time"),
            ("kanban::ticket::move", "ask each time"),
            ("kanban::comment::create", "ask each time"),
            ("bridge.invoke_async", "ask each time"),
            ("tmux::terminal::open", "ask each time"),
            ("tmux::panes::split", "ask each time"),
            ("voice::dictation::start", "ask each time"),
            ("harness::spawn", "ask each time"),
            ("kanban::ticket::delete", "ask each time"),
            ("database::deleteConnection", "ask each time"),
            ("storage::deleteObjects", "ask each time"),
            ("queue::discard-messages", "ask each time"),
            ("configuration::get", "ask each time"),
            ("provider::openai::check", "ask each time"),
        ] {
            assert_eq!(verdict(&as_it_comes, id), is, "{id}");
        }
        // Nobody classified it: it asks also when the chat acts by itself.
        let acts = lines(May::Itself, May::Itself, May::Itself, May::Ask);
        assert_eq!(verdict(&acts, "github::run::cancel"), "self");
        assert_eq!(verdict(&acts, "queue::redrive"), "ask each time");
        assert_eq!(verdict(&acts, "shop::refund"), "ask");
        assert_eq!(verdict(&acts, "shell::exec"), "ask each time");
        // Not to act: neither does what cannot be told from it.
        let reads = lines(May::Ask, May::Itself, May::Never, May::Ask);
        assert_eq!(verdict(&reads, "home::apply"), "ask");
        assert_eq!(verdict(&reads, "github::run::cancel"), "never");
        assert_eq!(verdict(&reads, "shop::refund"), "never");
        assert_eq!(verdict(&reads, "email::send"), "ask each time");
        let nothing = lines(May::Never, May::Never, May::Never, May::Never);
        for id in ["home::look", "home::apply", "shop::refund", "email::send"] {
            assert_eq!(verdict(&nothing, id), "never", "{id}");
        }
    }

    #[test]
    fn no_choice_lets_the_chat_out_of_its_lines() {
        for may in every_choice() {
            for id in [
                "home::chat::set",
                "home::chat::fresh",
                "home::chat::talk",
                "home::state::compare-and-set",
                "home::import",
                "home::here",
                "home::on-session-deleted",
                "approval::let-through",
                "approval::set-mode",
                "configuration::set",
                "harness::send",
                "harness::chat-settings::set",
                "session::append",
                "session::append-many",
                "session::store::get-entries",
                "voice::talk::start",
            ] {
                assert_eq!(verdict(&may, id), "never", "{id}");
            }
        }
    }

    /// Nothing that the repository's rules keep from agents is done here
    /// without the person.
    #[test]
    fn the_repositorys_rules_keep_none_of_it_from_agents() {
        let (_, rules) = include_str!("../../../iii-permissions.yaml")
            .split_once("\nrules:\n")
            .unwrap();
        let rules = rules.lines().filter_map(|line| line.strip_prefix("  - "));
        let rules: Vec<_> = rules.map(|rule| rule.trim().trim_matches('\'')).collect();
        for id in ARRANGE.iter().chain(READ).chain(ACT) {
            let about = |rule: &&&str| covers(rule.trim_start_matches('!'), id);
            let first = rules.iter().find(about);
            assert!(first.is_none_or(|rule| !rule.starts_with('!')), "{id}");
        }
    }
}
