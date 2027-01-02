//! The Chat harness `claude-code`: the interactive Claude Code CLI itself,
//! in its own background sessions (`claude --bg`), mirrored both ways. See
//! `worker.rs`. It shares this worker with the llm-router provider: the
//! models it lists and the replies it writes are the provider's
//! (`claude-code`), and a conversation runs on its Claude Code account
//! (`accounts.rs`), signed in as it (`folder.rs`).

pub mod accounts;
pub mod adopt;
pub mod ask;
pub mod attachments;
pub mod background;
pub mod behind;
pub mod bg;
pub mod bgproc;
pub mod cards;
pub mod catalog;
pub mod chat;
pub mod chat_mode;
pub mod check;
pub mod config;
pub mod delegated;
pub mod earlier;
pub mod edit;
pub mod ended;
pub mod folder;
pub mod handed_over;
pub mod held;
pub mod history;
pub mod hooks;
pub mod in_use;
pub mod inbox;
mod js;
pub mod labels;
pub mod limited;
pub mod message;
pub mod mirror;
pub mod named;
pub mod needs;
pub mod owner;
pub mod pane;
pub mod peer;
pub mod permission;
pub mod permit;
pub mod proxy;
pub mod put_back;
pub mod release;
pub mod rules;
pub mod sess;
pub mod settings;
pub mod shell;
pub mod skip;
pub mod steer;
pub mod stream;
pub mod subagents;
pub mod surface;
pub mod switch;
pub mod tell;
pub mod terminals;
pub mod turns;
pub mod util;
pub mod whose;
pub mod window;
pub mod worker;
