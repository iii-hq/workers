//! What a provider may answer for one launch, and the rules the browser holds
//! the answer to before anything of it is used.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Most switches a provider may add, and default switches it may drop.
const MAX_ARGS: usize = 32;
const MAX_ARG_LEN: usize = 1_024;
const MAX_ENV: usize = 32;
const MAX_ENV_VALUE_LEN: usize = 8_192;
const MAX_HEADERS: usize = 16;
const MAX_HEADER_VALUE_LEN: usize = 4_096;
/// Largest archive a provider may name (bytes).
pub const MAX_ARCHIVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The codes a provider's `error` may carry that the browser passes on. Any
/// other is `unrecognized`: a provider could put anything there, a key
/// included.
const PASSED_ON: &[&str] = &[
    "not_configured",
    "unsupported_platform",
    "unavailable",
    "refused",
];

/// Switches a provider may not add: they decide where the browser can be
/// driven from, which profile it opens, whether it is sandboxed, what it
/// trusts and where its traffic goes, all of which the browser owns, or the
/// browser sets them itself (window size, density, the live view's extension
/// and trials), where a second value would merge into one Chromium cannot read. This
/// guards against a provider unsettling those by accident; the build itself
/// is code the provider chose, trusted as an `executable` the operator names.
const RESERVED_SWITCHES: &[&str] = &[
    "allow-insecure-localhost",
    "allow-no-sandbox-job",
    "allow-running-insecure-content",
    "allow-sandbox-debugging",
    "allow-third-party-modules",
    "allowlisted-extension-id",
    "browser-subprocess-path",
    "disable-extensions",
    "disable-extensions-except",
    "disable-gpu-sandbox",
    "disable-namespace-sandbox",
    "disable-seccomp-filter-sandbox",
    "disable-setuid-sandbox",
    "disable-site-isolation-trials",
    "disable-web-security",
    "disable-webnn-compiler-sandbox",
    "disk-cache-dir",
    "force-device-scale-factor",
    "force-fieldtrials",
    "gpu-launcher",
    "gpu-sandbox-allow-sysv-shm",
    "guest",
    "headless",
    "host-resolver-rules",
    "host-rules",
    "ignore-certificate-errors",
    "ignore-certificate-errors-spki-list",
    "in-process-gpu",
    "incognito",
    "load-extension",
    "no-proxy-server",
    "no-sandbox",
    "no-zygote",
    "no-zygote-sandbox",
    "password-store",
    "profile-directory",
    "proxy-auto-detect",
    "proxy-bypass-list",
    "proxy-pac-url",
    "proxy-server",
    "remote-allow-origins",
    "remote-debugging-address",
    "remote-debugging-io-pipes",
    "remote-debugging-pipe",
    "remote-debugging-port",
    "renderer-cmd-prefix",
    "single-process",
    "ssl-key-log-file",
    "unsafely-treat-insecure-origin-as-secure",
    "use-mock-keychain",
    "user-data-dir",
    "utility-and-browser",
    "utility-cmd-prefix",
    "window-size",
    "zygote-cmd-prefix",
];

/// Default switches whose values add up (`--disable-features=A,B`): a
/// provider may add to them. Any other default switch with a value it may
/// replace only by dropping it too, since two values would merge into one
/// Chromium does not read (`--lang=en_US,de`).
const LIST_SWITCHES: &[&str] = &[
    "disable-features",
    "enable-blink-features",
    "enable-features",
];

/// Features a provider may not name in a list switch (`switch`, `feature`):
/// they take apart a sandbox or the site isolation the browser relies on.
/// Compared without regard to case. `NetworkServiceInProcess2` is the name
/// Chromium reads for an in-process network service, with no sandbox (the
/// `NetworkServiceInProcess` among chromiumoxide's defaults is an old name
/// Chromium no longer reads).
const RESERVED_FEATURES: &[(&str, &str)] = &[
    ("disable-features", "IsolateOrigins"),
    ("disable-features", "NetworkServiceFileAllowlist"),
    ("disable-features", "NetworkServiceSandbox"),
    ("disable-features", "NetworkServiceSyscallFilter"),
    ("disable-features", "site-per-process"),
    ("disable-features", "SitePerProcess"),
    ("enable-features", "NetworkServiceInProcess2"),
];

/// Environment variables a provider may not set: the dynamic loader's and
/// C library's, and those that move traffic or log TLS keys. Compared
/// without regard to case.
const RESERVED_ENV_PREFIXES: &[&str] = &["LD_", "DYLD_"];
const RESERVED_ENV: &[&str] = &[
    "ALL_PROXY",
    "GCONV_PATH",
    "GLIBC_TUNABLES",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NO_PROXY",
    "SSLKEYLOGFILE",
];

/// Default switches a provider may not drop: they keep the shared profile's
/// saved logins encrypted the way the browser's own launches read them.
const PROFILE_SWITCHES: &[&str] = &["password-store", "use-mock-keychain"];

/// Build ids that would clash with the names kept beside the builds.
const RESERVED_IDS: &[&str] = &["current", "previous"];

/// The headers the HTTP client owns.
const RESERVED_HEADERS: &[&str] = &[
    "connection",
    "content-length",
    "host",
    "transfer-encoding",
    "upgrade",
];

/// A value that is never printed: a header's or an environment variable's.
#[derive(Clone, PartialEq, Eq)]
pub struct Hidden(String);

impl Hidden {
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn for_tests(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<hidden>")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ArchiveFormat {
    #[serde(rename = "tar.gz")]
    TarGz,
    #[serde(rename = "zip")]
    Zip,
}

/// A build to download, as a provider named it and the browser checked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    /// Its folder in the browser's cache, and how status names it.
    pub id: String,
    pub url: url::Url,
    /// Sent with the download only.
    pub headers: Vec<(String, Hidden)>,
    /// Lowercase hex of the archive's SHA-256.
    pub sha256: String,
    pub format: ArchiveFormat,
    /// The binary's path inside the unpacked archive, `/`-separated.
    pub executable: String,
}

/// One switch to add: `--<name>` or `--<name>=<value>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    pub name: String,
    pub value: Option<String>,
}

/// What a provider answered for one launch, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub worker: String,
    pub build: Build,
    pub add: Vec<Switch>,
    /// Default switches left out, by name.
    pub drop: Vec<String>,
    pub env: Vec<(String, Hidden)>,
}

/// Why a provider's answer is not used: a fixed code and words of the
/// browser's own, never the provider's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub detail: String,
}

impl Refusal {
    pub(super) fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.detail, self.code)
    }
}

/// The reply as sent; checked by [`parse_reply`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    build: BuildReply,
    #[serde(default)]
    args: ArgsReply,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildReply {
    id: String,
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    sha256: String,
    format: ArchiveFormat,
    executable: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ArgsReply {
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    drop: Vec<String>,
}

fn invalid(field: &str, detail: impl Into<String>) -> Refusal {
    Refusal::new(
        &format!("provider_invalid_{field}"),
        format!("the provider's answer was not used: {}", detail.into()),
    )
}

/// Check a provider's reply. Pure, so every rule is tested without an engine.
pub fn parse_reply(worker: &str, reply: &Value) -> Result<Launch, Refusal> {
    if let Some(error) = reply.get("error").filter(|error| !error.is_null()) {
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let passed = PASSED_ON
            .iter()
            .find(|known| **known == code)
            .copied()
            .unwrap_or("unrecognized");
        return Err(Refusal::new(
            &format!("provider_{passed}"),
            format!("the `{worker}` worker supplied no Chromium (its code: {passed})"),
        ));
    }
    // serde's own message may quote what it could not read: only the field.
    let reply: Reply = serde_json::from_value(reply.clone())
        .map_err(|_| invalid("reply", "it is not a build, args and env as documented"))?;
    let build = check_build(reply.build)?;
    if reply.args.add.len() > MAX_ARGS || reply.args.drop.len() > MAX_ARGS {
        return Err(invalid("args", format!("more than {MAX_ARGS} switches")));
    }
    let add = reply
        .args
        .add
        .iter()
        .map(|arg| check_switch(arg))
        .collect::<Result<Vec<_>, _>>()?;
    let drop = reply
        .args
        .drop
        .iter()
        .map(|name| {
            let name = name.strip_prefix("--").unwrap_or(name);
            if is_default_switch(name) && !PROFILE_SWITCHES.contains(&name) {
                Ok(name.to_string())
            } else {
                Err(invalid(
                    "args",
                    "args.drop may name only switches the browser adds by default, \
                     and not the ones that decide how the profile's logins are encrypted",
                ))
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(merged) = add.iter().find(|switch| {
        has_default_value(&switch.name)
            && !LIST_SWITCHES.contains(&switch.name.as_str())
            && !drop.contains(&switch.name)
    }) {
        return Err(invalid(
            "args",
            format!(
                "args.add sets --{}, which the browser passes with a value of its own: drop it too to replace it",
                merged.name
            ),
        ));
    }
    if reply.env.len() > MAX_ENV {
        return Err(invalid("env", format!("more than {MAX_ENV} variables")));
    }
    let env = reply
        .env
        .into_iter()
        .map(|(name, value)| check_env(&name, &value).map(|()| (name, Hidden(value))))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Launch {
        worker: worker.to_string(),
        build,
        add,
        drop,
        env,
    })
}

fn check_build(build: BuildReply) -> Result<Build, Refusal> {
    let id_ok = (1..=128).contains(&build.id.len())
        && build
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && build.id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !RESERVED_IDS.contains(&build.id.as_str());
    if !id_ok {
        return Err(invalid(
            "build",
            "build.id must be 1-128 letters, digits, `.`, `_` or `-`, starting with a letter or digit, and not current or previous",
        ));
    }
    let url =
        url::Url::parse(&build.url).map_err(|_| invalid("build", "build.url is not a URL"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("build", "build.url carries a user"));
    }
    let secure = url.scheme() == "https" || (url.scheme() == "http" && is_loopback(&url));
    if !secure {
        return Err(invalid(
            "build",
            "build.url must be https (http only on this machine's loopback)",
        ));
    }
    if build.headers.len() > MAX_HEADERS {
        return Err(invalid("build", format!("more than {MAX_HEADERS} headers")));
    }
    let mut headers = Vec::with_capacity(build.headers.len());
    for (name, value) in build.headers {
        let name_ok = (1..=64).contains(&name.len())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !RESERVED_HEADERS.contains(&name.to_ascii_lowercase().as_str());
        let value_ok = value.len() <= MAX_HEADER_VALUE_LEN
            && value.chars().all(|c| c == ' ' || c.is_ascii_graphic());
        if !name_ok || !value_ok {
            return Err(invalid(
                "build",
                "a build header is not a plain name and printable value",
            ));
        }
        headers.push((name, Hidden(value)));
    }
    let sha_ok = build.sha256.len() == 64
        && build
            .sha256
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f'));
    if !sha_ok {
        return Err(invalid(
            "build",
            "build.sha256 is not 64 lowercase hex digits",
        ));
    }
    let exe_ok = (1..=256).contains(&build.executable.len())
        && !build.executable.starts_with('/')
        && !build.executable.contains('\\')
        // A drive (`C:/…`, `C:chrome.exe`) or a stream name on Windows.
        && !build.executable.contains(':')
        && build
            .executable
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && !build.executable.chars().any(|c| c.is_control());
    if !exe_ok {
        return Err(invalid(
            "build",
            "build.executable must be a relative path inside the archive",
        ));
    }
    Ok(Build {
        id: build.id,
        url,
        headers,
        sha256: build.sha256,
        format: build.format,
        executable: build.executable,
    })
}

pub(crate) fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn check_switch(arg: &str) -> Result<Switch, Refusal> {
    let refuse = || {
        invalid(
            "args",
            "args.add holds something that is not a `--switch` or `--switch=value`",
        )
    };
    if arg.len() > MAX_ARG_LEN || arg.chars().any(|c| c.is_control()) {
        return Err(refuse());
    }
    let body = arg.strip_prefix("--").ok_or_else(refuse)?;
    let (name, value) = match body.split_once('=') {
        Some((name, value)) => (name, Some(value.to_string())),
        None => (body, None),
    };
    let name_ok = !name.is_empty()
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !name_ok {
        return Err(refuse());
    }
    if RESERVED_SWITCHES.contains(&name) {
        return Err(invalid(
            "args",
            format!("args.add may not set --{name}, which the browser owns"),
        ));
    }
    // A feature is the part of an item before its parameters (`:`), its
    // group (`.`) or its trial (`<`), as Chromium reads it; a leading `*`
    // only asks for the default.
    let reserved = value.as_deref().and_then(|value| {
        value
            .split(',')
            .map(|item| {
                let feature = item.split(['<', ':', '.']).next().unwrap_or_default();
                feature.trim().trim_start_matches('*').trim()
            })
            .find(|feature| {
                RESERVED_FEATURES.iter().any(|(switch, reserved)| {
                    *switch == name && reserved.eq_ignore_ascii_case(feature)
                })
            })
    });
    if let Some(feature) = reserved {
        return Err(invalid(
            "args",
            format!(
                "args.add may not name {feature} in --{name}, which the browser keeps as it is"
            ),
        ));
    }
    Ok(Switch {
        name: name.to_string(),
        value,
    })
}

fn check_env(name: &str, value: &str) -> Result<(), Refusal> {
    let name_ok = (1..=128).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !name_ok {
        return Err(invalid("env", "an env name is not letters, digits and `_`"));
    }
    let upper = name.to_ascii_uppercase();
    if RESERVED_ENV_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
        || RESERVED_ENV.contains(&upper.as_str())
    {
        return Err(invalid(
            "env",
            "env may not set the loader's, the C library's, a proxy's or TLS key logging's variables",
        ));
    }
    if value.len() > MAX_ENV_VALUE_LEN || value.contains('\0') {
        return Err(invalid("env", "an env value is too long or holds a NUL"));
    }
    Ok(())
}

/// Whether chromiumoxide passes `name` by default with a value.
fn has_default_value(name: &str) -> bool {
    DEFAULT_ARGS
        .iter()
        .any(|(switch, values)| *switch == name && !values.is_empty())
}

/// Whether chromiumoxide passes `name` by default (it is in [`DEFAULT_ARGS`]).
fn is_default_switch(name: &str) -> bool {
    DEFAULT_ARGS.iter().any(|(switch, _)| *switch == name)
}

/// chromiumoxide 0.9's default arguments, `(switch, values)`, in its order. A
/// test in `session.rs` holds this list to what chromiumoxide itself passes.
pub const DEFAULT_ARGS: &[(&str, &[&str])] = &[
    ("disable-background-networking", &[]),
    (
        "enable-features",
        &["NetworkService", "NetworkServiceInProcess"],
    ),
    ("disable-background-timer-throttling", &[]),
    ("disable-backgrounding-occluded-windows", &[]),
    ("disable-breakpad", &[]),
    ("disable-client-side-phishing-detection", &[]),
    ("disable-component-extensions-with-background-pages", &[]),
    ("disable-default-apps", &[]),
    ("disable-dev-shm-usage", &[]),
    ("disable-features", &["TranslateUI"]),
    ("disable-hang-monitor", &[]),
    ("disable-ipc-flooding-protection", &[]),
    ("disable-popup-blocking", &[]),
    ("disable-prompt-on-repost", &[]),
    ("disable-renderer-backgrounding", &[]),
    ("disable-sync", &[]),
    ("force-color-profile", &["srgb"]),
    ("metrics-recording-only", &[]),
    ("no-first-run", &[]),
    ("enable-automation", &[]),
    ("password-store", &["basic"]),
    ("use-mock-keychain", &[]),
    ("enable-blink-features", &["IdleDetection"]),
    ("lang", &["en_US"]),
];

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;

    pub(in crate::chromium::provider) fn good_reply() -> Value {
        json!({
            "build": {
                "id": "vendor-146.0.1",
                "url": "https://downloads.example.com/146.0.1",
                "headers": { "Authorization": "Bearer secret-value-1234", "X-Platform": "linux-x64" },
                "sha256": "a".repeat(64),
                "format": "tar.gz",
                "executable": "chrome"
            },
            "args": {
                "add": ["--fingerprint=12345", "--fingerprint-platform=windows", "--disable-features=Foo"],
                "drop": ["--enable-automation"]
            },
            "env": { "VENDOR_LICENSE_KEY": "secret-value-1234" }
        })
    }

    #[test]
    fn a_good_reply_is_read_whole() {
        let launch = parse_reply("vendor", &good_reply()).unwrap();
        assert_eq!(launch.worker, "vendor");
        assert_eq!(launch.build.id, "vendor-146.0.1");
        assert_eq!(launch.build.format, ArchiveFormat::TarGz);
        assert_eq!(launch.build.executable, "chrome");
        assert_eq!(launch.build.headers.len(), 2);
        assert_eq!(
            launch.add,
            vec![
                Switch {
                    name: "fingerprint".into(),
                    value: Some("12345".into())
                },
                Switch {
                    name: "fingerprint-platform".into(),
                    value: Some("windows".into())
                },
                Switch {
                    name: "disable-features".into(),
                    value: Some("Foo".into())
                },
            ]
        );
        assert_eq!(launch.drop, vec!["enable-automation".to_string()]);
        assert_eq!(launch.env[0].0, "VENDOR_LICENSE_KEY");
        assert_eq!(launch.env[0].1.expose(), "secret-value-1234");
    }

    #[test]
    fn debug_output_never_shows_header_or_env_values() {
        let launch = parse_reply("vendor", &good_reply()).unwrap();
        let printed = format!("{launch:?}");
        assert!(!printed.contains("secret-value-1234"), "{printed}");
        assert!(printed.contains("<hidden>"));
    }

    #[test]
    fn an_error_reply_passes_on_only_known_codes() {
        let refused = parse_reply(
            "vendor",
            &json!({"error": {"code": "not_configured", "message": "x"}}),
        )
        .unwrap_err();
        assert_eq!(refused.code, "provider_not_configured");
        let odd = parse_reply(
            "vendor",
            &json!({"error": {"code": "cb_secret-value-1234", "message": "secret-value-1234"}}),
        )
        .unwrap_err();
        assert_eq!(odd.code, "provider_unrecognized");
        assert!(!odd.detail.contains("secret-value"), "{}", odd.detail);
    }

    #[test]
    fn a_malformed_reply_never_quotes_itself() {
        let mut reply = good_reply();
        reply["build"]["format"] = json!("secret-value-1234");
        let refused = parse_reply("vendor", &reply).unwrap_err();
        assert_eq!(refused.code, "provider_invalid_reply");
        assert!(
            !refused.detail.contains("secret-value"),
            "{}",
            refused.detail
        );
        let mut extra = good_reply();
        extra["surprise"] = json!(1);
        assert_eq!(
            parse_reply("vendor", &extra).unwrap_err().code,
            "provider_invalid_reply"
        );
    }

    #[test]
    fn build_rules() {
        let cases: &[(&str, Value)] = &[
            ("id", json!("../up")),
            ("id", json!(".hidden")),
            ("id", json!("")),
            ("id", json!("current")),
            ("id", json!("previous")),
            ("url", json!("http://downloads.example.com/x")),
            ("url", json!("file:///etc/passwd")),
            ("url", json!("https://user:pw@downloads.example.com/x")),
            ("sha256", json!("A".repeat(64))),
            ("sha256", json!("abc")),
            ("executable", json!("/usr/bin/chrome")),
            ("executable", json!("../chrome")),
            ("executable", json!("a//chrome")),
            ("executable", json!("a\\chrome")),
            ("executable", json!("C:/Program Files/Chromium/chrome.exe")),
            ("executable", json!("C:chrome.exe")),
        ];
        for (field, value) in cases {
            let mut reply = good_reply();
            reply["build"][*field] = value.clone();
            let refused = parse_reply("vendor", &reply).unwrap_err();
            assert_eq!(refused.code, "provider_invalid_build", "{field} = {value}");
        }
        let mut headers = good_reply();
        headers["build"]["headers"] = json!({ "Host": "elsewhere" });
        assert_eq!(
            parse_reply("vendor", &headers).unwrap_err().code,
            "provider_invalid_build"
        );
        headers["build"]["headers"] = json!({ "X-Bad": "line\nbreak" });
        assert_eq!(
            parse_reply("vendor", &headers).unwrap_err().code,
            "provider_invalid_build"
        );
    }

    #[test]
    fn loopback_http_is_allowed_for_a_local_provider() {
        for url in [
            "http://127.0.0.1:8123/b.tgz",
            "http://localhost:8123/b.tgz",
            "http://[::1]:8123/b",
        ] {
            let mut reply = good_reply();
            reply["build"]["url"] = json!(url);
            assert!(parse_reply("vendor", &reply).is_ok(), "{url}");
        }
    }

    #[test]
    fn switch_rules() {
        for bad in [
            "fingerprint=1",
            "--",
            "--Upper",
            "--remote-debugging-port=9222",
            "--no-sandbox",
            "--user-data-dir=/tmp/x",
            "--proxy-server=socks5://h:1",
            "--load-extension=/x",
            "--headless",
            "--window-size=1920,1080",
            "--force-device-scale-factor=1",
            "--disable-extensions",
            "--allowlisted-extension-id=abc",
            "--force-fieldtrials=Trial/Group",
            "--x\n--no-sandbox",
            "--disable-features=NetworkServiceSandbox",
            "--disable-features=A, NetworkServiceSandbox<Trial",
            "--disable-features=B,NetworkServiceSandbox:p/v",
            "--disable-features=NetworkServiceSandbox.Group",
            "--disable-features= networkservicesandbox ",
            "--disable-features=*NetworkServiceSandbox",
            "--disable-features=NetworkServiceSyscallFilter,NetworkServiceFileAllowlist",
            "--disable-features=IsolateOrigins",
            "--disable-features=site-per-process",
            "--no-zygote-sandbox",
            "--in-process-gpu",
            "--allow-sandbox-debugging",
            "--zygote-cmd-prefix=gdb",
            "--allow-no-sandbox-job",
            "--enable-features=NetworkServiceInProcess2",
            "--enable-features=A,NetworkServiceInProcess2.G",
        ] {
            let mut reply = good_reply();
            reply["args"]["add"] = json!([bad]);
            assert_eq!(
                parse_reply("vendor", &reply).unwrap_err().code,
                "provider_invalid_args",
                "{bad:?}"
            );
        }
        for profile in ["password-store", "use-mock-keychain"] {
            let mut reply = good_reply();
            reply["args"]["add"] = json!([format!("--{profile}=basic")]);
            assert_eq!(
                parse_reply("vendor", &reply).unwrap_err().code,
                "provider_invalid_args",
                "add {profile}"
            );
            let mut reply = good_reply();
            reply["args"]["drop"] = json!([profile]);
            assert_eq!(
                parse_reply("vendor", &reply).unwrap_err().code,
                "provider_invalid_args",
                "{profile}"
            );
        }
        // A default with a value of its own is replaced only by dropping it too.
        let mut reply = good_reply();
        reply["args"]["add"] = json!(["--lang=de"]);
        assert_eq!(
            parse_reply("vendor", &reply).unwrap_err().code,
            "provider_invalid_args"
        );
        reply["args"]["drop"] = json!(["lang"]);
        assert!(parse_reply("vendor", &reply).is_ok());
        let mut reply = good_reply();
        reply["args"]["drop"] = json!(["user-data-dir"]);
        assert_eq!(
            parse_reply("vendor", &reply).unwrap_err().code,
            "provider_invalid_args"
        );
        reply["args"]["drop"] = json!(["remote-debugging-port"]);
        assert_eq!(
            parse_reply("vendor", &reply).unwrap_err().code,
            "provider_invalid_args"
        );
    }

    #[test]
    fn env_rules() {
        for (name, value) in [
            ("LD_PRELOAD", "x"),
            ("ld_library_path", "x"),
            ("DYLD_INSERT_LIBRARIES", "x"),
            ("https_proxy", "http://elsewhere:1"),
            ("SSLKEYLOGFILE", "/tmp/keys"),
            ("1BAD", "x"),
            ("BAD-NAME", "x"),
            ("NUL", "a\0b"),
        ] {
            let mut reply = good_reply();
            reply["env"] = json!({ name: value });
            assert_eq!(
                parse_reply("vendor", &reply).unwrap_err().code,
                "provider_invalid_env",
                "{name}"
            );
        }
    }
}
