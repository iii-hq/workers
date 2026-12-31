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
/// carry, logs, traces and what Sentinel keeps of one error (they hold what every
/// call was given; its list has each problem's title with the values taken out,
/// how often it came and its state, as its widgets do), any file or address of
/// its choosing.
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
    "router::kinds",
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
    "storage::latestObjects",
    "storage::headObject",
    "database::listDatabases",
    "database::listTables",
    "database::describeTable",
    "database::describeSchema",
    "database::health",
    // Problems.
    "sentinel::status",
    "sentinel::groups::list",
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
    "kanban::overview::get",
    "kanban::ticket::list",
    "kanban::ticket::get",
    "kanban::ticket::links",
    "kanban::project::list",
    "kanban::milestone::list",
    "kanban::milestone::get",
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
    "router::draft",
    "router::title",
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
    "eval::configure",
    "eval::start*",
    "eval::analyze-session",
    "eval::reproduce",
    "judge*::evaluate",
    "harness::retry",
    "harness::turn*",
    "harness::side-chat::source::*",
    "harness::budget::raise",
    "a2ui::generate",
    "document::ocr",
    "memory-consolidate::run",
    "openwiki::ask*",
    "openwiki::diagram",
    "openwiki::generate",
    "openwiki::refresh",
    "openwiki::set-schedule",
    "shell::scm::*",
    "voice::speak",
    "voice::speech::summarize",
    "voice::transcribe",
    "sentinel::investigate*",
    "security-scan::request",
    "canvas::pictures",
    "voice::models::download",
    "voice::call::*",
    "iii-cloud::agent::*",
    "iii-cloud::agents::allow",
    "iii-cloud::api::write",
    "iii-cloud::auto::*",
    "iii-cloud::config::import",
    "iii-cloud::connect",
    "iii-cloud::deploy",
    "iii-cloud::disconnect",
    "iii-cloud::handoff",
    "iii-cloud::project::create*",
    "iii-cloud::promote",
    "iii-cloud::secret*",
    "iii-cloud::values::save",
    "github::run::rerun",
    // A card moved to To do starts the agent it is for, whoever the call says
    // moved it; a comment wakes who works on it. What a card says of its work,
    // and a milestone, are seen by whoever has the board open.
    "kanban::ticket::create",
    "kanban::ticket::update",
    "kanban::ticket::move",
    "kanban::ticket::plan",
    "kanban::ticket::criterion",
    "kanban::milestone::create",
    "kanban::milestone::update",
    "kanban::ticket::restore",
    "kanban::comment::create",
    "kanban::question::answer",
    // Written as the person, for an agent to act on, or for them to send.
    "a2ui::action",
    "canvas::notes::add",
    "canvas::notes::send",
    "canvas::hand",
    // Goes out, is seen by others, or cannot be taken back. To watch a pull
    // request can make a webhook on its repository, and to stop deletes it.
    "github::branch::create",
    "github::commit::create",
    "github::pr::watch",
    "github::pr::unwatch",
    "github::setup::enable-*",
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
    "github::gist::create",
    "github::gist::edit",
    "github::gist::comment",
    "github::gist::comment::edit",
    "email::send",
    "slack::assistant::*",
    "slack::bookmarks::add",
    "slack::call",
    "slack::chat::*",
    "slack::conversations::archive",
    "slack::conversations::create",
    "slack::conversations::invite",
    "slack::conversations::join",
    "slack::conversations::open",
    "slack::conversations::set-*",
    "slack::files::upload",
    "slack::notify",
    "slack::pins::add",
    "slack::reactions::add",
    "slack::views::*",
    "telegram-bot::notify",
    "telegram-bot::set-webhook",
    "whatsapp::*",
    "devin::api",
    "github::release::create",
    "security-scan::action*",
    "security-scan::execute",
    "storage::completeMultipartUpload",
    "storage::copyObject",
    "storage::moveObject",
    "storage::presign*",
    "storage::putObject",
    "storage::saveBucket",
    "storage::upload*",
    "tunnel::acquire",
    // Who reaches this machine, and what goes through it.
    "mesh::join::*",
    "mesh::leave",
    "tailscale::accounts::switch",
    "tailscale::bugreport",
    "tailscale::cert",
    "tailscale::connect",
    "tailscale::devices::authorize",
    "tailscale::devices::expire",
    "tailscale::devices::*::set",
    "tailscale::devices::rename",
    "tailscale::disconnect",
    "tailscale::dns::config::set",
    "tailscale::drive::share",
    "tailscale::exit-node::set",
    "tailscale::file::send",
    "tailscale::keys::create",
    "tailscale::log*",
    "tailscale::prefs::set",
    "tailscale::serve::add",
    "tailscale::share",
    "tailscale::tailnet::settings::set",
    "tailscale::update",
    "tailscale::users::approve",
    "tailscale::users::restore",
    "tailscale::users::role::set",
    "tailscale::users::suspend",
    // Runs what it is given, now or later: the card shows what that is. An
    // observer calls or wakes this chat at every event from then on, and a
    // redrive runs what the dead jobs name.
    "harness::observe",
    "queue::redrive*",
    "iii::queue::redrive*",
    "coder::create-file",
    "coder::move*",
    "coder::scaffold-worker",
    "coder::update-file",
    "shell::exec*",
    "shell::run",
    "shell::pty::*",
    "shell::fs::write",
    "shell::fs::sed",
    "shell::fs::chmod",
    "shell::fs::mv",
    "shell::turns::revert",
    "stories::builds::create",
    "worktree::land*",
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
    "queue::define",
    "engine::queue::enqueue",
    "iii::durable::publish",
    "mesh::call",
    "mcp-client::*",
    "github::api",
    "github::exec",
    "github::workflow::run",
    "iii-cloud::check",
    "iii-cloud::clone",
    "compose::add",
    "compose::*update",
    "compose::register",
    "ade::compose::*",
    // Who gets the text that is read aloud, and what is recorded.
    "voice::settings::set",
    "voice::presets::set",
    // What other agents are told, or what a worker keeps there.
    "ade::context::save",
    "directory::agents::create",
    "directory::agents::functions::add",
    "directory::agents::update",
    "directory::download-kit",
    "directory::kits::apply",
    "directory::skills::create",
    "directory::skills::download*",
    "directory::skills::update",
    "directory::system-prompts::create",
    "directory::system-prompts::update",
    "memory::rule::set",
    "state::barrier",
    "state::compare-and-set",
    "state::set",
    "state::update",
    "stream::set",
    // Whose account pays, and who answers.
    "harness::accounts::pin",
    "harness::accounts::set_default",
    "harness::accounts::sign_in::*",
    "harness::accounts::switch_now",
    "harness::accounts::update",
    // Shows secrets, or runs a query of its own: to explain one can run it.
    "router::provider::check",
    "router::provider::register",
    "router::provider::resolve",
    "router::provider::update_credential",
    "configuration::get",
    "voice::settings::get",
    "voice::presets::get",
    "voice::presets::list",
    "secrets::*",
    "database::query",
    "database::execute*",
    "database::explain",
    "database::insertRow",
    "database::saveConnection",
    "database::testConnection",
    "database::*Transaction",
    "database::transaction*",
    "database::prepareStatement",
    "database::runStatement",
    "database::terminateQuery",
];

/// Never, whatever the lines say: what would change the lines, the chat or who
/// is asked, what the iii app itself keeps from a chat, and what a worker
/// refuses to every agent, so that a yes would do nothing.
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
    // The person's own in the console: the harness refuses them to a chat.
    "harness::filesystem::grant",
    "harness::filesystem::revoke",
    "harness::folders::upsert",
    "harness::folders::delete",
    "harness::projects::create",
    "harness::projects::update",
    "harness::projects::upsert",
    "harness::projects::delete",
    "harness::projects::assign",
    // The harness refuses it to every agent: it queues a corrected message.
    "queue::replace",
    // The chats as they are written down, which the harness refuses to a chat
    // too. By name: `side-chat::source::*` is a side chat's own agent's.
    "harness::compact",
    "harness::side-chat::open",
    "harness::side-chat::close",
    "harness::side-chat::keep",
    "harness::side-chat::summarize",
    "harness::side-chat::consult",
    "harness::side-chat::digest",
    "harness::side-chat::said",
    "harness::side-chat::settle",
    "harness::side-chat::take-back",
    "session::store::*",
    "session::append*",
    "session::update-message",
    "session::set-meta",
    "session::patch-meta",
    "session::create",
    "session::ensure",
    "session::fork",
    "session::delete",
    "session::delete-attachment",
    "session::set-active-leaf",
    "session::set-draft",
    "session::set-harness",
    "session::set-status",
    "session::put-attachment",
    "session::upload-start",
    "session::upload-chunk",
    "session::upload-finish",
    "session::upload-abort",
    // The microphone, and the person's account by the minute.
    "voice::talk::*",
    "shell::workspace::*",
    // The person's own on the board, where they do it.
    "kanban::project::agents",
    "kanban::milestone::complete",
    "kanban::milestone::reopen",
    "kanban::milestone::delete",
    "kanban::team::*",
    "kanban::board::rekey",
    "kanban::inbox::read",
    "kanban::member::invite",
    "kanban::member::remove",
    "kanban::backup::create",
    "kanban::backup::restore",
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
            ("github::pr::watch", "ask each time"),
            ("github::pr::unwatch", "ask each time"),
            ("github::commit::create", "ask each time"),
            ("github::issue::create", "ask each time"),
            ("github::run::rerun", "ask each time"),
            ("kanban::overview::get", "self"),
            ("kanban::milestone::list", "self"),
            ("kanban::milestone::get", "self"),
            ("kanban::ticket::move", "ask each time"),
            ("kanban::ticket::plan", "ask each time"),
            ("kanban::ticket::criterion", "ask each time"),
            ("kanban::milestone::update", "ask each time"),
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
            // No goldens have these.
            ("database::explain", "ask each time"),
            ("database::browseTable", "ask"),
            ("directory::kits::apply", "ask each time"),
            ("judge-openai::evaluate", "ask each time"),
            ("mesh::join::token", "ask each time"),
            ("state::set", "ask each time"),
            ("storage::putObject", "ask each time"),
            ("storage::getObject", "ask"),
            ("voice::speak", "ask each time"),
            ("voice::speak::stop", "ask"),
            ("voice::settings::get", "ask each time"),
            ("voice::settings::set", "ask each time"),
            ("voice::presets::list", "ask each time"),
            ("voice::presets::get", "ask each time"),
            ("voice::presets::set", "ask each time"),
            ("voice::presets::remove", "ask each time"),
            ("whatsapp::messages", "ask each time"),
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

    /// The functions that the repository keeps the schema of, each with its
    /// line. One that is new or moved shows in the diff of this file, which is
    /// the time to ask whether a person would mind finding it done. (Of what
    /// says "asks", the harness refuses some to every agent.)
    #[test]
    fn every_function_of_the_repository_has_its_line_written_down() {
        let home = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut known = std::collections::BTreeMap::new();
        for worker in std::fs::read_dir(home.parent().unwrap()).unwrap() {
            let schemas = worker.unwrap().path().join("tests/golden/schemas");
            for file in std::fs::read_dir(schemas).into_iter().flatten() {
                let kept = std::fs::read_to_string(file.unwrap().path()).unwrap();
                let kept: Value = serde_json::from_str(&kept).unwrap();
                if let Some(id) = kept["function_id"].as_str() {
                    known.insert(id.to_string(), line_of(id));
                }
            }
        }
        assert!(known.len() > 900, "{}", known.len());
        let now: Vec<_> = known.iter().map(|(id, is)| format!("{id}  {is}")).collect();
        let now = now.join("\n") + "\n";
        let golden = home.join("tests/golden/lines.txt");
        if std::env::var_os("UPDATE_GOLDENS").is_some() {
            std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
            std::fs::write(&golden, &now).unwrap();
        }
        let before = std::fs::read_to_string(&golden).unwrap_or_default();
        let new = |line: &&str| !before.lines().any(|known| known == *line);
        let gone = |line: &&str| !now.lines().any(|known| known == *line);
        let moved = [
            now.lines().filter(new).collect::<Vec<_>>(),
            before.lines().filter(gone).collect(),
        ];
        assert_eq!(
            moved.concat(),
            [""; 0],
            "is each in the right one of the lists above? Then \
             `UPDATE_GOLDENS=1 cargo test every_function_of_the_repository`"
        );
    }

    fn line_of(id: &str) -> &'static str {
        let one = |list: &[&str]| list.iter().any(|pattern| covers(pattern, id));
        match () {
            () if one(DENIED) => "never",
            () if one(EACH_TIME) => "each time",
            () if one(&ARRANGE) => "arrange",
            () if one(READ) => "read",
            () if one(ACT) => "act",
            () => "asks",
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
                "harness::filesystem::grant",
                "harness::filesystem::revoke",
                "harness::compact",
                "harness::side-chat::open",
                "harness::side-chat::take-back",
                "harness::folders::upsert",
                "harness::projects::create",
                "harness::projects::delete",
                "session::append",
                "session::append-many",
                "session::store::get-entries",
                "session::create",
                "session::delete",
                "session::set-draft",
                "session::upload-finish",
                "voice::talk::start",
                "queue::replace",
                // kanban refuses these to a call made in an agent's turn: a
                // card for one asks for a yes that does nothing.
                "kanban::project::agents",
                "kanban::milestone::complete",
                "kanban::milestone::reopen",
                "kanban::milestone::delete",
                "kanban::team::share",
                "kanban::board::rekey",
                "kanban::inbox::read",
                "kanban::member::invite",
                "kanban::member::remove",
                "kanban::backup::create",
                "kanban::backup::restore",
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
