//! Reading a file of the project the conversation works in: the person sent
//! the agent to work in that folder, so opening a file there does not ask.
//!
//! This module decides by names alone, on the `fs_scope` the harness stamps
//! on every `shell::*` / `coder::*` call (it strips one the model wrote). The
//! gate opens no file: the `ide` worker resolves links, refuses what leaves
//! the folder and keeps its own list of protected files.
//!
//! What still asks: a name that looks like a secret; a hidden file or folder,
//! but for a few that never hold one; anything in a `config` or `data`
//! folder, where iii keeps its workers' settings and what they store, keys in
//! plain text among them; a search, which may print a line of any of those.

use std::path::{Component, Path};

use serde_json::Value;

use crate::ladder::CallView;
use crate::redact::is_credential_key;

const READ: [&str; 2] = ["coder::read-file", "shell::fs::read"];
/// These answer with names, never with what a file holds.
const LIST: [&str; 4] = [
    "coder::list-folder",
    "coder::tree",
    "shell::fs::ls",
    "shell::fs::stat",
];

const HIDDEN_BUT_OPEN: [&str; 5] = [
    ".github",
    ".gitignore",
    ".gitattributes",
    ".editorconfig",
    ".dockerignore",
];
const SETTINGS: [&str; 2] = ["config", "data"];
/// Words of a file name, its extension included, that say it holds a key.
const KEYS: [&str; 17] = [
    "env",
    "key",
    "keys",
    "pem",
    "p12",
    "pfx",
    "ppk",
    "jks",
    "keystore",
    "kdbx",
    "rsa",
    "dsa",
    "ecdsa",
    "ed25519",
    "kubeconfig",
    "tfstate",
    "tfvars",
];

/// Whether the call only reads, and only what is open in its own folder.
/// Anything this does not recognise is not: the call then asks, as any other.
pub fn is_open(call: &CallView<'_>) -> bool {
    let lists = LIST.contains(&call.function_id);
    if !lists && !READ.contains(&call.function_id) {
        return false;
    }
    // The folder is this machine's: in another namespace the same path is
    // another machine's file.
    if call.namespace != call.implicit_namespace {
        return false;
    }
    let args = call.arguments;
    if args.get("target").is_some_and(|t| t["kind"] != "host") {
        return false;
    }
    let scope = &args["fs_scope"];
    let Some(root) = scope["root"].as_str().filter(|r| r.starts_with('/')) else {
        return false;
    };
    if scope["boundary"] != "workspace" {
        return false;
    }
    let Some(paths) = paths(args) else {
        return false;
    };
    // A listing with no path is of the folder itself.
    (lists || !paths.is_empty()) && paths.iter().all(|path| path_is_open(root, path))
}

/// Every path the call names; `None` when one is not where it is expected.
fn paths(args: &Value) -> Option<Vec<&str>> {
    let mut found = Vec::new();
    if let Some(path) = args.get("path").filter(|p| !p.is_null()) {
        found.push(path.as_str()?);
    }
    if let Some(batch) = args.get("paths").filter(|p| !p.is_null()) {
        for item in batch.as_array()? {
            found.push(item.as_str().or_else(|| item["path"].as_str())?);
        }
    }
    Some(found)
}

fn path_is_open(root: &str, path: &str) -> bool {
    let path = Path::new(path);
    let inside = if path.is_absolute() {
        match path.strip_prefix(root) {
            Ok(inside) => inside,
            Err(_) => return false,
        }
    } else {
        path
    };
    inside.components().all(|part| match part {
        Component::CurDir => true,
        Component::Normal(name) => name.to_str().is_some_and(name_is_open),
        _ => false,
    })
}

fn name_is_open(name: &str) -> bool {
    let name = name.to_lowercase();
    if HIDDEN_BUT_OPEN.contains(&name.as_str()) {
        return true;
    }
    if name.starts_with(['.', '~']) || SETTINGS.contains(&name.as_str()) {
        return false;
    }
    let words = || name.split(|c: char| !c.is_alphanumeric());
    !words().any(|word| KEYS.contains(&word) || is_credential_key(word))
        && !words().collect::<String>().contains("serviceaccount")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn open(function_id: &str, mut args: Value) -> bool {
        if args.get("fs_scope").is_none() {
            args["fs_scope"] =
                json!({ "root": "/work/site", "grants": ["/work/other"], "boundary": "workspace" });
        }
        is_open(&CallView {
            session_id: "s_1",
            function_id,
            namespace: Some("laptop"),
            implicit_namespace: Some("laptop"),
            arguments: &args,
        })
    }

    fn reads(path: &str) -> bool {
        let read = open("coder::read-file", json!({ "path": path }));
        assert_eq!(
            read,
            open("shell::fs::read", json!({ "path": path })),
            "{path}"
        );
        read
    }

    #[test]
    fn a_file_of_the_project_is_open() {
        for path in [
            "README.md",
            "./src/main.rs",
            "/work/site/README.md",
            "docs/design-tokens.css",
            "src/tokenizer.rs",
            "src/monkey.ts",
            ".github/workflows/ci.yml",
            ".gitignore",
        ] {
            assert!(reads(path), "{path}");
        }
        assert!(open(
            "coder::read-file",
            json!({ "paths": ["a.md", { "path": "b.md", "line_from": 1 }] })
        ));
        for list in LIST {
            assert!(open(list, json!({ "path": "src" })), "{list}");
            assert!(open(list, json!({})), "{list}");
        }
    }

    #[test]
    fn a_secret_file_asks_wherever_it_is() {
        for path in [
            ".env",
            ".env.local",
            "deploy/.ENV",
            "prod.env",
            "env.production",
            "certs/server.key",
            "server.pem",
            "keys/id_rsa",
            "id_ed25519.bak",
            "credentials.json",
            "secrets/prod.yaml",
            "secrets-prod.yaml",
            "access_token",
            "clientSecret.json",
            "serviceAccountKey.json",
            "gcp-service-account.json",
            "passwords.txt",
            "terraform.tfstate",
            "kubeconfig.yaml",
            ".git/config",
            ".npmrc",
            ".ssh/config",
            ".aws/anything",
            // iii's own: its workers' settings and what they store.
            "config/llm-router.yaml",
            "data/session-manager/x.jsonl",
        ] {
            assert!(!reads(path), "{path}");
            assert!(!reads(&format!("/work/site/{path}")), "{path}");
        }
        // One among others is enough.
        assert!(!open(
            "coder::read-file",
            json!({ "paths": ["README.md", { "path": ".env" }] })
        ));
        assert!(!open(
            "coder::read-file",
            json!({ "path": "README.md", "paths": [".env"] })
        ));
    }

    #[test]
    fn what_leaves_the_folder_asks() {
        for path in [
            "/etc/hosts",
            "/work/site-two/README.md",
            "/work/other/README.md",
            "../other/README.md",
            "src/../../other/README.md",
            "/work/site/../other/README.md",
            "~/notes.txt",
        ] {
            assert!(!reads(path), "{path}");
        }
    }

    #[test]
    fn only_a_read_in_the_stamped_folder_is_open() {
        let path = json!({ "path": "README.md" });
        for function_id in [
            "coder::search",
            "shell::fs::grep",
            "coder::update-file",
            "coder::delete-file",
            "shell::fs::write",
            "shell::exec",
            "other::read-file",
        ] {
            assert!(!open(function_id, path.clone()), "{function_id}");
        }
        for scope in [
            json!(null),
            json!({}),
            json!({ "root": "", "boundary": "workspace" }),
            json!({ "root": "/work/site" }),
            json!({ "root": "/work/site", "boundary": "configured_roots" }),
        ] {
            let args = json!({ "path": "README.md", "fs_scope": scope });
            assert!(!open("coder::read-file", args.clone()), "{args}");
        }
        for args in [
            json!({}),
            json!({ "path": 7 }),
            json!({ "paths": "README.md" }),
            json!({ "paths": [] }),
            json!({ "paths": ["README.md", 7] }),
            json!({ "path": "README.md", "target": { "kind": "sandbox", "sandbox_id": "x" } }),
        ] {
            assert!(!open("coder::read-file", args.clone()), "{args}");
        }
    }

    #[test]
    fn a_read_in_another_machine_asks() {
        let args = json!({
            "path": "README.md",
            "fs_scope": { "root": "/work/site", "boundary": "workspace" }
        });
        for (namespace, implicit) in [(Some("laptop"), Some("desk")), (Some("laptop"), None)] {
            assert!(!is_open(&CallView {
                session_id: "s_1",
                function_id: "coder::read-file",
                namespace,
                implicit_namespace: implicit,
                arguments: &args,
            }));
        }
    }
}
