//! Grok Build through Cursor's own library, `@cursor/sdk`. The adapter that
//! speaks ACP for it is in `cursor/`, and part of this worker. The library is
//! not: iii downloads it from npm once a person said yes to its page.

use crate::before::{Before, Notice};
use crate::key::Kept;
use crate::registry::own::Own;

pub static GROK_BUILD: Own = Own {
    id: "grok-build-cursor",
    name: "Grok Build (Cursor)",
    description: "Grok Build on your Cursor account, through Cursor's SDK.",
    authors: &["Anysphere, the makers of Cursor"],
    license: Some("Cursor's Terms of Service"),
    website: Some("https://cursor.com/docs/sdk/typescript"),
    package: ("@cursor/sdk", "1.7.0"),
    node: (22, 13),
    adapter: include_str!("../cursor/dist/adapter.mjs"),
    at: "III_CURSOR_SDK",
    keeps: "III_CURSOR_STATE",
    key: Some(Kept {
        secret: "ACP_CLIENT_CURSOR_KEY",
        maker: "Cursor",
        page: "https://grok.com/dashboard/api-keys",
    }),
    before: Before {
        notice: Some(Notice {
            text: "Grok Build (Cursor) runs on your Cursor account. Cursor bills it to your plan, separately from an xAI or Grok subscription. Your messages and the code it reads go to Cursor. It also runs the hooks and MCP servers in your, your team's and your organization's Cursor settings without asking. The project's Cursor settings are left out. No plugins are loaded.",
            url: Some("https://cursor.com/pricing"),
        }),
        full_only: true,
    },
    notes: &[
        "Cursor's terms apply to this library (https://cursor.com/terms-of-service). iii doesn't ship it: npm brings it from Cursor's own release.",
        "It runs on your Cursor account. Cursor bills it to your plan there, separately from an xAI or Grok subscription. Your messages and the code it reads go to Cursor.",
        "You sign in on Cursor's page. The key it makes for iii is kept in iii's secrets worker, which has to run for that.",
        "It can't ask before each step yet, so it runs only in chats on Full, or where iii's settings for agents allow every request.",
        "It goes by your, your team's and your organization's Cursor settings, with the hooks and MCP servers in them. The project's Cursor settings are left out. No plugins are loaded.",
        "Each chat that is open with it takes about 110 to 250 MB of memory, until it was quiet for a while.",
    ],
};
