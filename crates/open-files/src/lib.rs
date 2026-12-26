//! Which files of a project an agent may read without a person's approval, by
//! their names alone. `approval-gate` lets a call that names only these
//! through, and the `ide` worker's `coder::search` looks only into these when
//! the gate asks it to, so the two never differ.
//!
//! Closed: a name that looks like a secret; a hidden file or folder, but for a
//! few that never hold one; anything in a `config` or `data` folder, where iii
//! keeps its workers' settings and what they store, keys in plain text among
//! them.

use std::path::{Component, Path};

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

/// Endings that name a credential, matched against a key trimmed, lowercased
/// and with `-` and `_` removed (`accessToken`, `x-api-key`, `client_secret`,
/// `"Authorization "`). Plural `tokens` is left out on purpose: `max_tokens`,
/// `tokens_used` and `token_count` are usage figures, not credentials; the
/// plurals that are credentials are listed whole.
const CREDENTIAL_ENDINGS: [&str; 39] = [
    "password",
    "passwords",
    "passwordconfirm",
    "passwordconfirmation",
    "passwd",
    "passcode",
    "passphrase",
    "secret",
    "secrets",
    "token",
    "accesstokens",
    "apitokens",
    "authtokens",
    "refreshtokens",
    "jwt",
    "bearer",
    "apikey",
    "apikeys",
    "accesskey",
    "accesskeys",
    "secretkey",
    "secretkeys",
    "privatekey",
    "privatekeys",
    "privatekeypem",
    "sshkey",
    "sshkeys",
    "signingkey",
    "signingkeys",
    "clientkey",
    "clientkeys",
    "auth",
    "authorization",
    "authheader",
    "authheaders",
    "credential",
    "credentials",
    "cookie",
    "cookies",
];

/// Endings that look like a credential but name a pagination cursor
/// (`pageToken`, `next_page_token`): an opaque position in a listing, which
/// a policy may read and which grants nothing on its own.
const CURSOR_ENDINGS: [&str; 1] = ["pagetoken"];

/// Whether a key, or a word of a file name, says that it holds a credential.
/// It catches camelCase, kebab-case and compound names (`githubToken`,
/// `clientSecret`, `privateKey`, `x-api-key`, `Set-Cookie`,
/// `aws_credentials`), but not a page token (`next_page_token`).
pub fn is_credential_key(key: &str) -> bool {
    let normalised: String = key
        .trim()
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect();
    if CURSOR_ENDINGS
        .iter()
        .any(|ending| normalised.ends_with(ending))
    {
        return false;
    }
    CREDENTIAL_ENDINGS
        .iter()
        .any(|ending| normalised.ends_with(ending))
}

/// Whether `path`, absolute or relative to the folder `root`, is inside it and
/// open by every name on the way. By the names alone: it opens nothing and
/// follows no link.
pub fn path_is_open(root: impl AsRef<Path>, path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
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

/// Whether a file or folder of this name is open, whatever holds it.
pub fn name_is_open(name: &str) -> bool {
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
    use super::*;

    fn is_open(path: &str) -> bool {
        let open = path_is_open("/work/site", path);
        assert_eq!(
            open,
            path_is_open("/work/site", format!("/work/site/{path}")),
            "{path}"
        );
        open
    }

    #[test]
    fn a_file_of_the_project_is_open() {
        for path in [
            "README.md",
            "./src/main.rs",
            "docs/design-tokens.css",
            "src/tokenizer.rs",
            "src/monkey.ts",
            ".github/workflows/ci.yml",
            ".gitignore",
        ] {
            assert!(is_open(path), "{path}");
        }
    }

    #[test]
    fn a_name_that_may_hold_a_secret_is_closed_wherever_it_is() {
        for path in [
            ".env",
            "deploy/.ENV",
            "prod.env",
            "certs/server.key",
            "keys/id_rsa",
            "credentials.json",
            "secrets/prod.yaml",
            "clientSecret.json",
            "serviceAccountKey.json",
            ".git/config",
            "config/llm-router.yaml",
            "data/session-manager/x.jsonl",
            "app/Config/x.yaml",
        ] {
            assert!(!is_open(path), "{path}");
        }
    }

    #[test]
    fn what_is_outside_the_folder_is_closed() {
        for path in ["/etc/hosts", "/work/site-two/README.md", "../README.md"] {
            assert!(!path_is_open("/work/site", path), "{path}");
        }
    }
}
