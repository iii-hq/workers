//! Who may record a decision. The engine stamps every call with the name of
//! the connection that made it (`caller.worker_name`): `iii call` arrives as
//! `iii-cli:call`, a page the console hosts as `browser:` and eight hex
//! characters that change with every connection, a call an agent makes through
//! the harness or an MCP client as `harness` or `mcp-server`. The functions
//! that decide for a person (`approval::resolve` and those that change a
//! session's trust) accept only callers the configuration's `deciders` names.
//!
//! A name says which connection made the call, not who sits behind it, and a
//! connection chooses its own name. An
//! agent that runs `iii call` arrives as `iii-cli:call`, as a person at a
//! terminal does, and no list tells the two apart. An MCP server or a harness
//! that runs under another name (compose names a worker after its container,
//! `mcp-server-team`) is not recognized either: the default admits it, and
//! only a list without `*` keeps it out.

/// Never deciders, whatever the configuration says: `harness` and
/// `mcp-server`, which make calls for agents, and the engine, whose name an
/// observer's delivery carries, so a decision function an observer targets
/// would decide for whoever set the observer up.
pub const NEVER_DECIDE: &[&str] = &["harness", "mcp-server", "iii-engine"];

/// The start of the name `rbac-proxy` gives a worker behind it, unless its
/// auth function granted the worker its own name. No such caller decides:
/// what stands behind the proxy is often an MCP server, and the proxy puts
/// the name the worker chose at the end, so the start is all that says so.
pub const PROXIED_PREFIX: &str = "rbac-proxy:";

/// Whether a caller under `name` never decides, whatever the list says.
pub fn never_decides(name: &str) -> bool {
    NEVER_DECIDE.contains(&name) || name.starts_with(PROXIED_PREFIX)
}

/// The default list: every caller except those that never decide.
pub fn default_deciders() -> Vec<String> {
    vec![ANY.to_string()]
}

/// Whether `deciders` is the default, which is not written to the
/// configuration: a gate from before the setting refuses a field it does not
/// know.
pub fn is_default(deciders: &[String]) -> bool {
    deciders == [ANY]
}

/// The entry that admits every caller except those that never decide.
pub const ANY: &str = "*";

/// A list entry ending in `:` admits every caller whose name starts with it.
pub fn is_prefix(entry: &str) -> bool {
    entry.ends_with(':')
}

/// Why `deciders` cannot be used as written, if it cannot.
pub fn check(deciders: &[String]) -> Result<(), String> {
    for (index, entry) in deciders.iter().enumerate() {
        if entry.is_empty() || entry.chars().any(char::is_whitespace) {
            return Err(format!(
                "entry {index} must be a caller name without whitespace"
            ));
        }
        if entry == ":" {
            return Err(format!(
                "entry {index} is a prefix of nothing: write the part before the colon"
            ));
        }
        if never_decides(entry) {
            return Err(format!(
                "entry {index} names `{entry}`, which never decides"
            ));
        }
    }
    Ok(())
}

/// The caller of the invocation the calling task runs for, as the engine
/// named it.
pub fn caller_name() -> Option<String> {
    iii_sdk::current_invocation()
        .and_then(|invocation| invocation.caller)
        .and_then(|caller| caller.worker_name)
        .filter(|name| !name.is_empty())
}

/// Whether `caller` may decide under `deciders`, and if not, why.
pub fn admits(deciders: &[String], caller: Option<&str>) -> Result<(), String> {
    let Some(name) = caller else {
        return Err(
            "the call arrived without a caller name, so the gate cannot tell who decides; call again"
                .to_string(),
        );
    };
    if never_decides(name) {
        let instead = if name.starts_with(PROXIED_PREFIX) {
            "a client a person uses needs a fixed name, granted in the proxy's `worker_names`"
        } else {
            "a person decides, from a client of their own such as the console"
        };
        return Err(format!(
            "`{name}` never decides, whatever `deciders` says; {instead}"
        ));
    }
    if deciders.iter().any(|entry| entry == ANY) || names(deciders, name) {
        Ok(())
    } else {
        Err(format!(
            "`{name}` is not in the gate's `deciders`; decide with `iii call` or add the caller to `deciders`"
        ))
    }
}

/// Whether an entry other than `*` covers `name`: the operator chose this
/// caller, rather than letting everyone decide.
pub fn names(deciders: &[String], name: &str) -> bool {
    deciders.iter().any(|entry| {
        if is_prefix(entry) {
            name.starts_with(entry.as_str())
        } else {
            entry != ANY && name == entry
        }
    })
}

/// Log, once per load, that a prefix entry admits every connection under it.
pub fn warn_on_prefixes(deciders: &[String]) {
    for entry in deciders.iter().filter(|entry| is_prefix(entry)) {
        tracing::warn!(
            prefix = %entry,
            "approval-gate deciders admit every caller whose name starts with this prefix: for `browser:`, every page the console hosts, any worker's page among them"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|e| (*e).to_string()).collect()
    }

    #[test]
    fn the_default_admits_every_caller_but_agents_and_the_engine() {
        let deciders = default_deciders();
        for admitted in [
            "iii-cli:call",
            "browser:93d38f18",
            "telegram-bot",
            "harness-tui-1f0c",
        ] {
            assert!(admits(&deciders, Some(admitted)).is_ok(), "{admitted}");
        }
        for refused in NEVER_DECIDE {
            assert!(admits(&deciders, Some(refused)).is_err(), "{refused}");
        }
    }

    #[test]
    fn only_a_list_that_is_not_the_default_is_written() {
        let mut cfg = crate::config::WorkerConfig::default();
        assert!(cfg.to_json().get("deciders").is_none());
        cfg.deciders = list(&["iii-cli:call"]);
        assert_eq!(
            cfg.to_json()["deciders"],
            serde_json::json!(["iii-cli:call"])
        );
    }

    #[test]
    fn a_named_list_admits_its_names_and_nothing_else() {
        let deciders = list(&["iii-cli:call"]);
        assert!(admits(&deciders, Some("iii-cli:call")).is_ok());
        for refused in ["browser:93d38f18", "telegram-bot", "some-worker", "iii-cli"] {
            assert!(admits(&deciders, Some(refused)).is_err(), "{refused}");
        }
    }

    #[test]
    fn an_agent_never_decides_even_when_listed_by_prefix() {
        // `check` refuses the name itself; a prefix cannot reach it either,
        // and `admits` refuses it whatever the list.
        let deciders = list(&["harness", "mcp-"]);
        for agent in NEVER_DECIDE {
            assert!(admits(&deciders, Some(agent)).is_err(), "{agent}");
        }
        assert!(check(&list(&["harness"])).is_err());
        assert!(check(&list(&["iii-engine"])).is_err());
    }

    #[test]
    fn a_name_the_proxy_gave_never_decides() {
        for proxied in [
            "rbac-proxy:0b9c1f1e-7d1c-4f43-9f0e-2f1d6c1b7a55:mcp-server",
            "rbac-proxy:mcp::mcp-server",
            "rbac-proxy:0b9c1f1e-7d1c-4f43-9f0e-2f1d6c1b7a55:browser:93d38f18",
        ] {
            for deciders in [&["*"][..], &["rbac-proxy:"], &[proxied]] {
                assert!(admits(&list(deciders), Some(proxied)).is_err(), "{proxied}");
            }
            assert!(check(&list(&[proxied])).is_err(), "{proxied}");
        }
        assert!(check(&list(&["rbac-proxy:"])).is_err());
    }

    #[test]
    fn a_refusal_says_who_can_decide_instead() {
        let refusal = |name| admits(&default_deciders(), Some(name)).unwrap_err();
        assert!(refusal("rbac-proxy:mcp::telegram-bot").contains("`worker_names`"));
        for name in NEVER_DECIDE {
            let why = refusal(name);
            assert!(why.contains("a person decides"), "{why}");
            // An agent reads this one: it gets no command to decide with.
            assert!(!why.contains("iii call"), "{why}");
        }
    }

    #[test]
    fn an_mcp_server_under_another_name_is_kept_out_by_a_list_only() {
        let renamed = Some("mcp-server-team");
        assert!(admits(&default_deciders(), renamed).is_ok());
        assert!(admits(&list(&["iii-cli:call", "browser:"]), renamed).is_err());
    }

    #[test]
    fn the_engine_s_observer_deliveries_never_decide() {
        assert!(admits(&list(&["iii-"]), Some("iii-engine")).is_err());
        assert!(check(&list(&["iii-engine"])).is_err());
    }

    #[test]
    fn the_wildcard_names_nobody() {
        assert!(!names(&default_deciders(), "iii-cli:call"));
        assert!(!names(&default_deciders(), ANY));
        let mixed = list(&["*", "iii-cli:call", "browser:"]);
        assert!(names(&mixed, "iii-cli:call"));
        assert!(names(&mixed, "browser:93d38f18"));
        assert!(!names(&mixed, "some-worker"));
        assert!(admits(&mixed, Some("some-worker")).is_ok());
    }

    #[test]
    fn a_call_without_a_name_is_refused() {
        assert!(admits(&default_deciders(), None).is_err());
    }

    #[test]
    fn a_prefix_admits_only_names_under_it() {
        let deciders = list(&["browser:"]);
        assert!(admits(&deciders, Some("browser:31fd3973")).is_ok());
        assert!(admits(&deciders, Some("browser")).is_err());
        assert!(admits(&deciders, Some("iii-cli:call")).is_err());
        // Without the colon an entry is a whole name.
        assert!(admits(&list(&["browser"]), Some("browser:31fd3973")).is_err());
    }

    #[test]
    fn a_list_is_checked_entry_by_entry() {
        assert!(check(&default_deciders()).is_ok());
        assert!(check(&list(&["iii-cli:call", "browser:"])).is_ok());
        assert!(check(&list(&["*"])).is_ok());
        assert!(check(&list(&[""])).is_err());
        assert!(check(&list(&[" iii-cli:call"])).is_err());
        assert!(check(&list(&[":"])).is_err());
        assert!(check(&[]).is_ok());
    }
}
