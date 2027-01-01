//! What a field of the list may hold.

/// The longest address, argument or value.
const MAX_ADDRESS: usize = 2_048;
const MAX_WORD: usize = 1_024;

/// Variables that change which program or library runs, where it reads its
/// settings, whom it trusts or which engine it talks to.
const KEPT: [&str; 34] = [
    "ALL_PROXY",
    "APPDATA",
    "BASH_ENV",
    "CDPATH",
    "ENV",
    "HOME",
    "HOMEDRIVE",
    "HOMEPATH",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "IFS",
    "JAVA_TOOL_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "LOCALAPPDATA",
    "LOGNAME",
    "NODE_EXTRA_CA_CERTS",
    "NODE_OPTIONS",
    "NODE_PATH",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "NO_PROXY",
    "PATH",
    "PATHEXT",
    "PERL5LIB",
    "PERL5OPT",
    "RUBYLIB",
    "RUBYOPT",
    "SHELL",
    "SSL_CERT_DIR",
    "SSL_CERT_FILE",
    "TMPDIR",
    "USER",
    "USERPROFILE",
    "ZDOTDIR",
    "_JAVA_OPTIONS",
];
const KEPT_PREFIXES: [&str; 9] = [
    "BUN_",
    "DYLD_",
    "GIT_",
    "III_",
    "LD_",
    "NPM_CONFIG_",
    "PYTHON",
    "UV_",
    "XDG_",
];

/// It becomes part of a harness id and a folder's name.
pub(super) fn is_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

/// It becomes a folder's name, so it can't start with a dot.
pub(super) fn is_version(version: &str) -> bool {
    (1..=128).contains(&version.len())
        && version.starts_with(|c: char| c.is_ascii_alphanumeric())
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

pub(super) fn is_sha256(sum: &str) -> bool {
    sum.len() == 64
        && sum
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `https`, a host by name, and nothing two programs could read in two ways:
/// no user, no port, no number as the host, no character that would need
/// escaping.
pub(super) fn is_address(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let labels: Vec<&str> = host.split('.').collect();
    address.len() <= MAX_ADDRESS
        && labels.len() >= 2
        && labels.iter().all(|label| is_label(label))
        // Else a number: an address of a computer, not a name.
        && labels
            .last()
            .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_alphabetic()))
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b))
}

fn is_label(label: &str) -> bool {
    !label.is_empty()
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The command as a path inside its download, separated by `/`. The list
/// writes `./agent`, `agent.exe` and `./folder\agent.exe`.
pub(super) fn inner_path(command: &str) -> Option<String> {
    let command = command.strip_prefix("./").unwrap_or(command);
    let parts: Vec<&str> = command.split(['/', '\\']).collect();
    let inside = is_plain(command)
        && parts
            .iter()
            // A `:` names a drive or a hidden part of a file on Windows.
            .all(|part| !matches!(*part, "" | "." | "..") && !part.contains(':'));
    inside.then(|| parts.join("/"))
}

pub(super) fn npm_package(package: &str) -> Option<(&str, &str)> {
    let (name, version) = package.rsplit_once('@')?;
    let bare = match name.strip_prefix('@') {
        Some(scoped) => {
            let (scope, bare) = scoped.split_once('/')?;
            is_id(scope).then_some(bare)?
        }
        None => name,
    };
    (is_id(bare) && is_exact(version)).then_some((name, version))
}

pub(super) fn python_package(package: &str) -> Option<(&str, &str)> {
    let (name, version) = package
        .split_once("==")
        .or_else(|| package.split_once('@'))?;
    (is_id(&name.to_ascii_lowercase()) && is_exact(version)).then_some((name, version))
}

/// `1.2.3`, with or without `-beta.1` or `+build`. Never `latest`, `^1` or `1`.
fn is_exact(version: &str) -> bool {
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let numbers: Vec<&str> = core.split('.').collect();
    is_version(version)
        && numbers.len() == 3
        && numbers
            .iter()
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn may_set(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    name.len() <= 128
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !KEPT.contains(&upper.as_str())
        && !KEPT_PREFIXES.iter().any(|prefix| upper.starts_with(prefix))
}

/// Text that runs: what a person sees of it is all there is.
pub(super) fn is_plain(text: &str) -> bool {
    text.len() <= MAX_WORD && !text.chars().any(is_unseen)
}

/// Text that is only read: on one line, without characters that can't be
/// seen or that turn the direction of what follows, and at most `max` long.
pub(super) fn shown(text: &str, max: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let seen = words
        .join(" ")
        .chars()
        .filter(|c| !is_unseen(*c))
        .collect::<String>();
    let seen = seen.trim();
    match seen.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", seen[..end].trim_end()),
        None => seen.to_string(),
    }
}

fn is_unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}
