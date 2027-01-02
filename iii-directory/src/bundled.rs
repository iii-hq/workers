//! Assets bundled with the worker: system prompts and agent profiles.
//! Each ships embedded in the binary and behaves like the harness's
//! built-in default: it is always visible in its family's `list`/`get`, a
//! LOCAL file with the same name shadows it, editing it copy-on-writes that
//! local file, and deleting the local file falls back to the bundled copy
//! immediately — no file is ever seeded or resurrected on disk by the
//! worker itself.

use std::path::PathBuf;

use crate::fs_source::{self, FsAgent};

/// `(file stem, full on-disk form — frontmatter included)`.
const RAW: &[(&str, &str)] = &[("iii-minimal", include_str!("../prompts/iii-minimal.md"))];

/// Bundled agent profiles — the base identities other profiles build on
/// with `extends: <id>`.
///
/// * `default` — what new sessions start from, shown in the chat gallery as
///   "Default": the `agents/default.md` of the `iii/base` kit, the only copy
///   of that text. iii-directory installs the kit by itself
///   ([`crate::kits::auto`]) and the installed file shadows this one, so the
///   bundled copy serves before that, without a registry, and once the kit
///   is removed: every profile that `extends: default` keeps resolving. Its
///   body starts with the bundled `iii-minimal` system prompt's, byte for
///   byte (a test pins it).
/// * `iii` — the harness default prompt, verbatim; `hidden: true` keeps it
///   out of the new-session gallery while it stays a valid parent and is
///   still runnable by id.
/// * `iii-minimal` — the previous id of `default`, now a hidden alias
///   ([`III_MINIMAL_ALIAS`]) so existing `extends: iii-minimal` chains,
///   saved sessions, and explicit invocations keep resolving.
const AGENTS_RAW: &[(&str, &str)] = &[
    ("default", include_str!("../../kits/base/agents/default.md")),
    ("iii", include_str!("../prompts/iii.md")),
    ("iii-minimal", III_MINIMAL_ALIAS),
];

/// `iii-minimal` as a compatibility alias: no body of its own, so it
/// resolves to `default`'s prompt, skills, functions, and model through the
/// ordinary `extends` chain. A local `agents/iii-minimal.md` still shadows
/// it like any bundled profile.
const III_MINIMAL_ALIAS: &str = "---\n\
name: iii-minimal\n\
description: \"Deprecated alias of the bundled `default` profile. Use extends: default.\"\n\
extends: default\n\
hidden: true\n\
---\n";

/// One bundled prompt, split the way the read paths serve it.
pub struct BundledPrompt {
    pub name: &'static str,
    pub description: String,
    pub body: String,
    /// The full file form (frontmatter included) — what `raw: true`
    /// round-trips into the editor.
    pub raw: &'static str,
}

pub fn bundled_system_prompts() -> impl Iterator<Item = BundledPrompt> {
    RAW.iter().map(|(name, raw)| {
        let (description, body) = split(raw);
        BundledPrompt {
            name,
            description,
            body,
            raw,
        }
    })
}

pub fn bundled_system_prompt(name: &str) -> Option<BundledPrompt> {
    bundled_system_prompts().find(|prompt| prompt.name == name)
}

/// Every bundled agent profile as a scan row (`builtin: true`, empty
/// `abs_path`), parsed through the same frontmatter gate as on-disk
/// profiles. A bundled file that failed the gate would be dropped here —
/// the unit test below rules that out.
pub fn bundled_agents() -> Vec<FsAgent> {
    AGENTS_RAW
        .iter()
        .filter_map(|(id, raw)| {
            let fm = fs_source::parse_agent_frontmatter(raw).ok()?;
            Some(fs_source::agent_from_frontmatter(
                (*id).to_string(),
                fm,
                PathBuf::new(),
                true,
            ))
        })
        .collect()
}

/// The full file form of one bundled agent profile — what `raw: true`
/// round-trips into the editor, and the source an `update` copy-on-writes.
pub fn bundled_agent_raw(id: &str) -> Option<&'static str> {
    AGENTS_RAW
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(_, raw)| *raw)
}

/// Minimal frontmatter split for OUR OWN build-time assets (a test pins
/// that every bundled file parses): `description:` line out of the leading
/// `---` block, everything after the block as the body.
fn split(raw: &str) -> (String, String) {
    let Some(rest) = raw.strip_prefix("---\n") else {
        return (String::new(), raw.to_string());
    };
    let Some((frontmatter, body)) = rest.split_once("\n---\n") else {
        return (String::new(), raw.to_string());
    };
    let description = frontmatter
        .lines()
        .find_map(|line| line.strip_prefix("description:"))
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    (description, body.trim_start_matches('\n').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every bundled asset must actually parse — a malformed frontmatter
    /// block would ship an unusable built-in.
    #[test]
    fn bundled_prompts_parse_and_carry_the_minimal_identity() {
        let prompts: Vec<_> = bundled_system_prompts().collect();
        assert!(!prompts.is_empty());
        for prompt in &prompts {
            assert!(!prompt.description.is_empty(), "{}", prompt.name);
            assert!(!prompt.body.trim().is_empty(), "{}", prompt.name);
            assert!(prompt.raw.starts_with("---\n"), "{}", prompt.name);
            crate::functions::prompts::validate_name(prompt.name).unwrap();
        }
        let minimal = bundled_system_prompt("iii-minimal").unwrap();
        assert!(minimal.body.starts_with("You are an iii agent."));
        for id in ["iii", "default"] {
            let (_, body) = fs_source::split_frontmatter(bundled_agent_raw(id).unwrap());
            let body = body.replace('\n', " ");
            assert!(
                body.contains("Use the response language named in your session context (the language of the user's first message); switch only when the user explicitly asks for another language"),
                "{id}"
            );
            assert!(
                body.contains("never one inferred from names, paths, or the locale; if unclear, respond in English"),
                "{id}"
            );
            assert!(!body.contains("latest message"), "{id}");
            assert!(body.contains("Search capabilities stay in English"), "{id}");
            assert!(body.contains("Use the fewest turns and calls"), "{id}");
            assert!(body.contains("at most one call with"), "{id}");
            assert!(
                body.contains("@session(id=\"<session_id>\"), never a bare id"),
                "{id}"
            );
        }
        assert!(bundled_system_prompt("nope").is_none());
    }

    /// Every request of a chat on this profile carries it, and a new chat of the
    /// console's starts there. A text that grew on purpose raises its number.
    #[test]
    fn the_default_profile_does_not_grow_unseen() {
        let (_, body) = fs_source::split_frontmatter(bundled_agent_raw("default").unwrap());
        let bytes = body.len();
        assert!(
            bytes <= 19_100,
            "{bytes} bytes: say it shorter, or raise the number on purpose"
        );
    }

    #[test]
    fn bundled_agents_parse_and_carry_the_base_identity() {
        let agents = bundled_agents();
        assert_eq!(
            agents.len(),
            AGENTS_RAW.len(),
            "every bundled profile must pass the frontmatter gate"
        );
        for agent in &agents {
            assert!(agent.builtin, "{}", agent.name);
            assert!(agent.abs_path.as_os_str().is_empty(), "{}", agent.name);
            assert!(!agent.description.is_empty(), "{}", agent.name);
            crate::functions::prompts::validate_name(&agent.name).unwrap();
        }
        let by_id = |id: &str| agents.iter().find(|a| a.name == id).unwrap();
        // The two real bases extend nothing.
        for id in ["default", "iii"] {
            assert!(
                by_id(id).extends.is_none(),
                "{id}: a bundled base extends nothing"
            );
        }
        let (_, default_body) = fs_source::split_frontmatter(bundled_agent_raw("default").unwrap());
        assert!(default_body.starts_with("You are an iii agent."));
        assert!(bundled_agent_raw("nope").is_none());
    }

    /// The gallery presentation the first-run experience relies on:
    /// `default` is visible as "Default" with its own composer example,
    /// `iii` is hidden but still a base.
    #[test]
    fn bundled_gallery_presentation() {
        let agents = bundled_agents();
        let by_id = |id: &str| agents.iter().find(|a| a.name == id).unwrap();
        let default = by_id("default");
        assert_eq!(default.display_name, "Default");
        assert!(!default.hidden);
        assert_eq!(
            default.composer_placeholder.as_deref(),
            Some("Explain how this project works…")
        );
        assert!(
            by_id("iii").hidden,
            "`iii` stays bundled but out of the gallery"
        );
    }

    /// `iii-minimal` is a hidden, body-less alias of `default`: every
    /// `extends: iii-minimal` chain resolves to the same identity as before.
    #[test]
    fn bundled_iii_minimal_is_a_hidden_alias_of_default() {
        let agents = bundled_agents();
        let alias = agents.iter().find(|a| a.name == "iii-minimal").unwrap();
        assert!(alias.hidden);
        assert_eq!(alias.extends.as_deref(), Some("default"));
        assert!(alias.composer_placeholder.is_none());
        let (_, body) = fs_source::split_frontmatter(bundled_agent_raw("iii-minimal").unwrap());
        assert!(
            body.trim().is_empty(),
            "the alias carries no prompt of its own"
        );
    }

    /// The `default` profile (the `iii/base` kit's) opens with the identity
    /// the `iii-minimal` system prompt ships; they cannot drift without this
    /// failing.
    #[test]
    fn bundled_default_agent_body_opens_with_the_iii_minimal_system_prompt() {
        let (_, agent_body) = fs_source::split_frontmatter(bundled_agent_raw("default").unwrap());
        let (_, prompt_body) =
            fs_source::split_frontmatter(bundled_system_prompt("iii-minimal").unwrap().raw);
        assert!(agent_body.starts_with(prompt_body));
    }

    /// The general MCP rules: frontmatter like the other shipped skills, and
    /// each rule with the functions it points to.
    #[test]
    fn the_mcp_rules_skill_names_each_rule() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/for-mcp-agents.md");
        let raw =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let (fm, body) = fs_source::split_frontmatter(&raw);
        let fm = fm.expect("frontmatter");
        assert!(fm.contains("name: iii-directory-for-mcp-agents"), "{fm}");
        assert!(fm.contains("description:"), "{fm}");
        for needle in [
            "configuration::set",
            "compose::add",
            "ade::compose::edit",
            "worker-compose.yaml",
            "iii_observe",
            "cron::on-tick",
            "iii_secret_store",
            "secret://",
            "observable: false",
            "ade::status",
            "http::status",
            "III_URL",
            "directory::search_functions",
            "engine::functions::info",
        ] {
            assert!(body.contains(needle), "{needle} missing");
        }
        // `harness::on-timer` is the harness's; an MCP agent does not have it.
        assert!(!body.contains("harness::on-timer"));
        let flat = body.replace('\n', " ");
        // iii_observations_sse creates its own observer; it does not stream
        // an existing iii_observe observer's observations.
        assert!(
            !flat.contains("or stream them with"),
            "SSE described as a reader"
        );
        assert!(
            flat.contains("`iii_observations_sse` instead of `iii_observe`"),
            "{flat}"
        );
        // Session observers end with the MCP session; a lasting schedule
        // belongs to a worker.
        assert!(flat.contains("removed when the MCP session ends"), "{flat}");
        assert!(flat.contains("a worker you control"), "{flat}");
    }

    /// The bundled `iii` body IS the harness default identity, byte for byte.
    /// The include below resolves only in the monorepo layout (test-only),
    /// which is the point: the two copies cannot drift without this failing.
    #[test]
    fn bundled_iii_agent_body_is_the_harness_default_prompt() {
        let raw = bundled_agent_raw("iii").unwrap();
        let (_, body) = fs_source::split_frontmatter(raw);
        assert_eq!(body, include_str!("../../harness/prompts/default.txt"));
    }

    #[test]
    fn bundled_prompts_teach_namespaces() {
        for id in ["default", "iii"] {
            let (_, body) = fs_source::split_frontmatter(bundled_agent_raw(id).unwrap());
            let normalized = body.replace('\n', " ");
            assert!(
                normalized.contains(
                    "If a search candidate lists `namespaces`, its id exists in each of them"
                ),
                "{id}"
            );
            assert!(
                normalized.contains("next to `function`, never inside `payload`"),
                "{id}"
            );
            assert!(
                !normalized.contains("Do not add `namespace` or `file` yourself."),
                "{id}"
            );
        }
    }

    /// A decision with discrete options goes through `harness::ask` (a card
    /// the user clicks), never a question or numbered list written in text;
    /// the turn ends on it and the answer is the user's next message. Every
    /// bundled base identity teaches it, so profiles that extend `default`
    /// (or its `iii-minimal` alias) learn it without restating it.
    #[test]
    fn bundled_prompts_teach_asking_the_user() {
        let body_of = |id: &str| {
            let (_, body) = fs_source::split_frontmatter(bundled_agent_raw(id).unwrap());
            body.to_string()
        };
        let bodies = [
            (
                "system prompt iii-minimal",
                bundled_system_prompt("iii-minimal").unwrap().body,
            ),
            ("agent default", body_of("default")),
            ("agent iii", body_of("iii")),
        ];
        for (name, body) in bodies {
            let normalized = body.replace('\n', " ");
            assert!(
                body.contains("## Asking the user"),
                "{name} has no `## Asking the user` section"
            );
            assert!(
                body.contains("harness::ask"),
                "{name} never teaches how to ask the user to choose"
            );
            assert!(
                normalized.contains("the answer arrives as the user's next message"),
                "{name} never says where the answer to harness::ask arrives"
            );
            assert!(
                normalized.contains("do not also write the question in text"),
                "{name} lets the model repeat the question in text"
            );
        }
    }
}
