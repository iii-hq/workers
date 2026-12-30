//! Config for the browser worker. Numeric caps are HARD ceilings — a caller
//! may ask for less per call, never more. Buffer sizes, timeouts, and the
//! scheme allowlist are read per call, so they hot-reload. `engine`,
//! `executable`, `headless`, and the viewport are read when the shared
//! browser process launches (the first live tab after boot or after every
//! tab went to sleep); `data_dir` is a startup setting.

use std::collections::BTreeMap;
use std::sync::Arc;

use arc_swap::ArcSwap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub type SharedConfig = Arc<ArcSwap<WorkerConfig>>;

/// Which browser engine the worker drives for interactive sessions. All
/// speak the Chrome DevTools Protocol, so every `browser::*` function works
/// the same; what differs is what has to be installed and how it launches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BrowserEngine {
    /// A system Chrome/Chromium/Edge, launched with a persistent profile.
    #[default]
    Chromium,
    /// [Lightpanda](https://lightpanda.io): a single binary written in Zig
    /// (DOM + V8, no rendering), no browser install, a fraction of Chrome's
    /// memory. Always headless; `lightpanda serve` is spawned on a loopback
    /// port and driven over CDP. No live view or real screenshots: it has no
    /// layout or paint, so screencast, pick mode, and computed styles are
    /// unavailable, and `file://` pages cannot be opened.
    Lightpanda,
    /// [Obscura](https://github.com/h4ckf0r0day/obscura): a single Rust
    /// binary (V8 plus its own layout and paint engine), no browser install.
    /// Always headless; `obscura serve` is spawned on a loopback port and
    /// driven over CDP. It paints, so screenshots and the live view work,
    /// but long-tail CSS and web APIs can differ from Chromium, phone
    /// emulation only resizes the viewport, and `file://` pages cannot be
    /// opened.
    Obscura,
}

/// One ICE server for the live view's video, as `RTCPeerConnection` takes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IceServer {
    /// `stun:` or `turn:` urls.
    pub urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

impl BrowserEngine {
    pub fn as_str(self) -> &'static str {
        match self {
            BrowserEngine::Chromium => "chromium",
            BrowserEngine::Lightpanda => "lightpanda",
            BrowserEngine::Obscura => "obscura",
        }
    }

    /// An engine the worker spawns as its own `serve` child and only
    /// connects to, rather than one chromiumoxide launches.
    pub fn is_spawned_server(self) -> bool {
        self != BrowserEngine::Chromium
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SecurityMode {
    #[default]
    Safe,
    Compat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ScraplingDefaults {
    pub impersonate: String,
    pub headless: bool,
    pub network_idle: bool,
    pub proxy: String,
    pub include_html: bool,
}

impl Default for ScraplingDefaults {
    fn default() -> Self {
        Self {
            impersonate: "chrome".to_string(),
            headless: true,
            network_idle: false,
            proxy: String::new(),
            include_html: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ScraplingConfig {
    pub security_mode: SecurityMode,
    pub chromium_executable: String,
    pub allow_loopback: bool,
    pub defaults: ScraplingDefaults,
    pub max_bulk_concurrency: u64,
    pub max_sessions: u64,
    pub session_idle_timeout_s: u64,
    pub adaptive_storage_path: String,
    pub adaptive_max_bytes: u64,
    /// Append the browser::* scraping guidance to agent system prompts.
    /// Hot-applies: flipping it in the console observes or disposes the
    /// pre-generate hook live, no restart (same knob the Python scrapling
    /// worker and the fp/web workers carry).
    pub inject_guidance: bool,
}

impl Default for ScraplingConfig {
    fn default() -> Self {
        Self {
            security_mode: SecurityMode::Safe,
            chromium_executable: String::new(),
            allow_loopback: false,
            defaults: ScraplingDefaults::default(),
            max_bulk_concurrency: 5,
            max_sessions: 8,
            session_idle_timeout_s: 900,
            adaptive_storage_path: "./data/scrapling/elements.db".to_string(),
            adaptive_max_bytes: 268_435_456,
            inject_guidance: true,
        }
    }
}

impl ScraplingConfig {
    pub fn startup_snapshot(&self) -> ScraplingStartupConfig {
        ScraplingStartupConfig {
            max_sessions: self.max_sessions,
            session_idle_timeout_s: self.session_idle_timeout_s,
            adaptive_storage_path: iii_worker_paths::resolve_path(&self.adaptive_storage_path)
                .to_string_lossy()
                .into_owned(),
        }
    }

    pub fn adaptive_quota(&self) -> Option<u64> {
        (self.security_mode == SecurityMode::Safe).then_some(self.adaptive_max_bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScraplingStartupConfig {
    pub max_sessions: u64,
    pub session_idle_timeout_s: u64,
    pub adaptive_storage_path: String,
}

pub const fn scrapling_compat_supported() -> bool {
    cfg!(all(
        feature = "scrapling-compat",
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum OriginPolicyDecision {
    Allow,
    Deny,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OriginPolicy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<OriginPolicyDecision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downloads: Option<OriginPolicyDecision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uploads: Option<OriginPolicyDecision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scripting: Option<OriginPolicyDecision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedOriginPolicy {
    pub access: bool,
    pub downloads: bool,
    pub uploads: bool,
    pub scripting: bool,
}

impl Default for ResolvedOriginPolicy {
    fn default() -> Self {
        Self {
            access: true,
            downloads: true,
            uploads: true,
            scripting: true,
        }
    }
}

impl OriginPolicy {
    fn resolve(&self) -> ResolvedOriginPolicy {
        let allowed = |decision| decision != Some(OriginPolicyDecision::Deny);
        ResolvedOriginPolicy {
            access: allowed(self.access),
            downloads: allowed(self.downloads),
            uploads: allowed(self.uploads),
            scripting: allowed(self.scripting),
        }
    }
}

fn configured_origin_policy_for<'a>(
    config: &'a WorkerConfig,
    raw_url: &str,
) -> Option<&'a OriginPolicy> {
    let policies = config.origin_policies.as_ref()?;
    let parsed = url::Url::parse(raw_url).ok()?;
    let origin = parsed.origin().ascii_serialization();
    let host = parsed.host_str();
    let mut host_match = None;

    for (key, policy) in policies {
        if let Ok(key_url) = url::Url::parse(key)
            && key_url.host_str().is_some()
        {
            if origin != "null" && key_url.origin().ascii_serialization() == origin {
                return Some(policy);
            }
            continue;
        }
        if host.is_some_and(|request_host| key.eq_ignore_ascii_case(request_host)) {
            host_match = Some(policy);
        }
    }

    host_match
}

pub fn origin_policy_for(config: &WorkerConfig, raw_url: &str) -> ResolvedOriginPolicy {
    configured_origin_policy_for(config, raw_url)
        .or(config.default_origin_policy.as_ref())
        .map(OriginPolicy::resolve)
        .unwrap_or_default()
}

pub fn origin_policy_config_key_for(config: &WorkerConfig, raw_url: &str) -> &'static str {
    if configured_origin_policy_for(config, raw_url).is_some() {
        "origin_policies"
    } else {
        "default_origin_policy"
    }
}

pub fn origin_label(raw_url: &str) -> String {
    let Ok(parsed) = url::Url::parse(raw_url) else {
        return raw_url.to_string();
    };
    let origin = parsed.origin().ascii_serialization();
    if origin == "null" {
        raw_url.to_string()
    } else {
        origin
    }
}

/// `frame_density` out of the box: twice the CSS pixels, what a phone's view
/// needs for legible text (measured against 1: the same tap-to-frame time
/// and frame rate, about 2.5x the bytes while the page changes, 10-15% more
/// Chromium memory).
pub const DEFAULT_FRAME_DENSITY: f64 = 2.0;

/// At 47 MiB, padded base64 leaves over 1 MiB for the envelope in the
/// iii-sdk 0.27 64 MiB JSON message limit.
pub const DEFAULT_RENDER_PDF_MAX_BYTES: u64 = 47 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WorkerConfig {
    /// Browser engine for interactive sessions: `chromium` (default, a
    /// system Chrome/Chromium/Edge), `lightpanda` (the standalone
    /// Lightpanda binary, always headless, no rendering), or `obscura` (the
    /// standalone Obscura binary, always headless, renders). Applies the
    /// next time the browser process launches.
    pub engine: BrowserEngine,
    /// Absolute path to the engine's executable — a Chromium/Chrome binary,
    /// or the `lightpanda` / `obscura` binary for those engines. Empty
    /// string auto-detects: a system install (Chrome, Chromium, Edge), or
    /// `lightpanda` / `obscura` on PATH.
    pub executable: String,
    /// A worker that supplies the Chromium for interactive sessions and
    /// `browser::render-pdf-page`, as `{ worker, timeout_ms }` (a plain
    /// worker name; `timeout_ms` for asking it, the engine lookup included).
    /// Each launch of the shared browser asks `<worker>::browser::launch` for
    /// a build (a download with its SHA-256, kept in this worker's cache),
    /// switches to add or leave out, and environment variables for that
    /// launch. Unset, or when the provider fails, the browser launches its own
    /// Chromium as without it. Applies the next time the browser process
    /// launches; Scrapling's browser tiers and `browser::render-html` never
    /// use it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chromium_provider: Option<crate::chromium::provider::ChromiumProvider>,
    /// Where the browser keeps its state, like a browser's profile folder:
    /// `profile/` (cookies, localStorage, logins — shared by every regular
    /// tab), `downloads/`, `recordings/`, and `tabs.json` (open tabs and
    /// their history, so they come back after a restart). Incognito tabs
    /// never write here, except a recording somebody asked for.
    /// Relative to the compose project; read at startup.
    pub data_dir: String,
    /// Launch sessions headless. Set false to watch a real window locally.
    pub headless: bool,
    /// Maximum tabs kept live (with a page open) at once. Opening or waking
    /// a tab past this puts the least recently used unwatched tab to sleep;
    /// it fails only when every live tab is being watched.
    pub max_sessions: u64,
    /// Per-session console ring-buffer capacity (entries).
    pub console_buffer: u64,
    /// Per-session network ring-buffer capacity (entries).
    pub network_buffer: u64,
    /// Viewport width for new sessions (pixels).
    pub viewport_width: u32,
    /// Viewport height for new sessions (pixels).
    pub viewport_height: u32,
    /// Timeout used when the caller omits `timeout_ms` (navigation and
    /// evaluate, which take a caller `timeout_ms`).
    pub default_timeout_ms: u64,
    /// Hard ceiling on per-call timeout; caller `timeout_ms` is clamped DOWN
    /// to this.
    pub max_timeout_ms: u64,
    /// Put a tab to sleep (close its page, keep the tab) after it has gone
    /// unused and unwatched this long (ms); selecting it loads the page
    /// again. Incognito and attached tabs close instead. 0 disables.
    pub inactive_after_ms: u64,
    /// JPEG quality for `browser::screenshot` (1-100).
    pub screenshot_quality: u64,
    /// Pixel density of the live view, 1-3. The default, 2, keeps text
    /// sharp in a phone's view. Every tab renders at this density, so expect
    /// about 10-15% more Chromium memory; on a small host running many agent
    /// tabs, set 1. Screenshots, PDFs, picks and `act` coordinates stay in
    /// CSS pixels. Applies when the browser next launches.
    // Above 1 Chromium launches with `--force-device-scale-factor`, and a
    // viewer asking for a sharper picture (`browser::screencast::start` with
    // `viewer_id` and `scale`) gets frames up to this many pixels per CSS
    // pixel (the console, no scale, still gets CSS-sized frames).
    #[schemars(range(min = 1, max = 3))]
    pub frame_density: f64,
    /// JPEG quality of the live view's frames (1-100). Separate from
    /// `screenshot_quality`: agents' screenshots stay small, the view people
    /// watch stays sharp.
    pub live_view_quality: u64,
    /// Show the live page as video: smooth scrolling, and fingers, mouse and
    /// keys that reach the page at once. The video goes from this machine
    /// straight to the one that watches. Off, or where there is no way
    /// between the two, the page shows as pictures sent through iii, as it
    /// does for incognito tabs, attached browsers and the other engines.
    /// Applies when the browser next launches.
    // It took the place of `live_view` (`screencast` or `webrtc`), whose
    // default was written into every stored value: a new default there would
    // have changed nothing. A stored `live_view` is accepted, whatever it
    // holds, and not read.
    pub live_video: bool,
    /// ICE servers for the live view's video, when the one that watches is
    /// on another network and there is no direct way (`stun:`/`turn:` urls).
    pub live_view_ice_servers: Vec<IceServer>,
    /// Most bits per second one video of the live view may use (kbps,
    /// 500-100000). It adapts below it to what the network carries.
    #[schemars(range(min = 500, max = 100000))]
    pub live_view_max_kbps: u64,
    /// Days a recording of a tab stays in the worker before it is deleted;
    /// 0 keeps it until you delete it. Put one in Storage to keep it for
    /// good. Recordings saved in a folder you chose are never deleted.
    pub recordings_max_days: u64,
    /// Megabytes all the recordings in the worker may take together; past
    /// it the oldest are deleted first, never the newest nor one being
    /// recorded. 0 is no limit.
    pub recordings_max_mb: u64,
    /// URL schemes `browser::navigate` accepts.
    ///
    /// `file` ships enabled so a local file can be opened. Note what that
    /// permits: unlike the workers that read files directly, navigation is
    /// not checked against a session's filesystem scope, so any caller that
    /// reaches `browser::navigate` can open any file this process can read.
    /// Narrow the list on a shared or multi-tenant machine. Rendering a PDF
    /// does not need it: `browser::render-pdf-page` takes the bytes.
    pub allowed_schemes: Vec<String>,
    /// Maximum nodes serialized by `browser::snapshot` before truncation.
    pub max_snapshot_nodes: u64,
    /// Largest PDF `browser::render-pdf-page` accepts, in bytes once
    /// decoded. The bytes travel base64 over the bus and sit in memory for
    /// the render, so a larger one is refused. Default 47 MiB.
    #[schemars(range(min = 1))]
    pub render_pdf_max_bytes: u64,
    /// Concurrent PDF renders per worker, from decoding through cleanup.
    #[schemars(range(min = 1))]
    pub render_pdf_max_concurrent: usize,
    /// Overall deadline for one PDF render, including queueing, startup,
    /// loading, settling and capture. Cleanup can finish after this deadline.
    #[schemars(range(min = 1))]
    pub render_pdf_timeout_ms: u64,
    /// Fallback access policy when no exact-origin or bare-host entry matches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_origin_policy: Option<OriginPolicy>,
    /// Exact-origin and bare-host policies. Exact origins take precedence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_policies: Option<BTreeMap<String, OriginPolicy>>,
    /// Expose the session's visited-page list.
    pub allow_history_access: bool,
    /// Let callers import cookies with `browser::cookies::set`.
    pub allow_cookie_import: bool,
    /// Allow `browser::sessions::attach` to connect to an already-running
    /// browser and adopt its tabs. Off by default: attaching reaches the
    /// user's real profile with its logged-in sessions, so it is opt-in.
    pub allow_attach: bool,
    /// Proxies an incognito tab may be opened through
    /// (`browser::sessions::start` with `incognito: true` and `proxy`), as
    /// `scheme://host:port` with scheme `http`, `https`, `socks4` or
    /// `socks5`. A caller-chosen proxy decides where a tab's traffic leaves
    /// from, so the operator lists the ones allowed; empty (the default)
    /// allows none. Entries carry no credentials: the worker does not
    /// answer a proxy's login. Read per call; a tab already open keeps its
    /// proxy until it closes.
    #[serde(deserialize_with = "proxy_list")]
    pub allowed_proxies: Vec<String>,
    /// Hosts neither a tab nor a scraping function may reach, as Chromium's
    /// patterns: a host, an address or `host:port`, with `*` and `?`
    /// (`*.internal.example`, `10.*`, `fd??:*`, or `*:3113` for a port under
    /// every name). IPv6 without brackets. They hold for pages, frames,
    /// scripts, sockets and redirects, with and without a proxy, for people
    /// and agents alike. Chromium engine and safe scraping mode only. Applies
    /// to tabs when the browser next launches, to scraping calls at once.
    pub blocked_hosts: Vec<String>,
    /// Hosts that stay reachable although `blocked_hosts` covers them, as
    /// `host` or `host:port`, without wildcards. A tab cannot have a proxy
    /// beside them. The private addresses that safe scraping mode refuses stay
    /// refused.
    pub allowed_hosts: Vec<String>,
    /// Native Scrapling compatibility settings. These are isolated from the
    /// interactive browser runtime above.
    pub scrapling: ScraplingConfig,
    /// Internal compatibility projection for routes that have not yet moved
    /// to the private Scrapling runtime. It is populated from `scrapling` and
    /// is deliberately absent from the public configuration schema/wire.
    #[serde(skip)]
    #[schemars(skip)]
    pub allow_loopback: bool,
    /// Internal compatibility projection; see `allow_loopback`.
    #[serde(skip)]
    #[schemars(skip)]
    pub max_bulk_concurrency: u64,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            engine: BrowserEngine::Chromium,
            executable: String::new(),
            chromium_provider: None,
            data_dir: "./data/browser".to_string(),
            headless: true,
            max_sessions: 4,
            console_buffer: 500,
            network_buffer: 500,
            viewport_width: 1280,
            viewport_height: 800,
            default_timeout_ms: 30_000,
            max_timeout_ms: 120_000,
            inactive_after_ms: 1_800_000,
            screenshot_quality: 60,
            frame_density: DEFAULT_FRAME_DENSITY,
            live_view_quality: 70,
            live_video: true,
            live_view_ice_servers: Vec::new(),
            live_view_max_kbps: 25_000,
            recordings_max_days: 7,
            recordings_max_mb: 2_048,
            allowed_schemes: vec!["http".to_string(), "https".to_string(), "file".to_string()],
            max_snapshot_nodes: 2_000,
            render_pdf_max_bytes: DEFAULT_RENDER_PDF_MAX_BYTES,
            render_pdf_max_concurrent: 2,
            render_pdf_timeout_ms: 90_000,
            default_origin_policy: None,
            origin_policies: None,
            allow_history_access: true,
            allow_cookie_import: true,
            allow_attach: false,
            allowed_proxies: Vec::new(),
            blocked_hosts: Vec::new(),
            allowed_hosts: Vec::new(),
            scrapling: ScraplingConfig::default(),
            allow_loopback: false,
            max_bulk_concurrency: 5,
        }
    }
}

impl WorkerConfig {
    pub fn json_schema() -> serde_json::Value {
        serde_json::to_value(schemars::schema_for!(WorkerConfig))
            .expect("WorkerConfig schema serializes")
    }

    /// Parse from a JSON object; missing keys fall back to defaults
    /// (`#[serde(default)]`). The configuration worker may store the value
    /// under a `browser` wrapper or flat — accept both.
    pub fn from_json(v: &serde_json::Value) -> Result<WorkerConfig, String> {
        let inner = v.get("browser").unwrap_or(v);
        let mut config: WorkerConfig = serde_json::from_value(inner.clone())
            .map_err(|e| format!("invalid browser config: {e}"))?;
        config.validate()?;
        config.sync_scrapling_projection();
        Ok(config)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    pub fn into_shared(mut self) -> SharedConfig {
        self.sync_scrapling_projection();
        Arc::new(ArcSwap::from_pointee(self))
    }

    pub fn validate(&self) -> Result<(), String> {
        self.validate_with_compat_support(scrapling_compat_supported())
    }

    fn validate_with_compat_support(&self, compat_supported: bool) -> Result<(), String> {
        if self.scrapling.security_mode == SecurityMode::Compat && !compat_supported {
            return Err(
                "browser.scrapling.security_mode=compat is unsupported on this target; compat requires Tier-1 Linux x86_64 or aarch64"
                    .to_string(),
            );
        }
        if self.render_pdf_max_concurrent == 0 {
            return Err("render_pdf_max_concurrent must be at least 1".to_string());
        }
        if self.render_pdf_timeout_ms == 0 {
            return Err("render_pdf_timeout_ms must be at least 1".to_string());
        }
        if self.render_pdf_max_bytes == 0 {
            return Err("render_pdf_max_bytes must be at least 1".to_string());
        }
        if let Some(provider) = &self.chromium_provider {
            provider.validate()?;
        }
        for (index, entry) in self.allowed_proxies.iter().enumerate() {
            normalize_proxy(entry).map_err(|e| format!("allowed_proxies[{index}]: {e}"))?;
        }
        crate::blocked_hosts::check_patterns(self)?;
        if !self.blocked_hosts.is_empty() && self.engine != BrowserEngine::Chromium {
            return Err("blocked_hosts needs the chromium engine".to_string());
        }
        if !self.blocked_hosts.is_empty() && self.allow_attach {
            return Err(
                "blocked_hosts cannot hold in an attached browser: turn allow_attach off"
                    .to_string(),
            );
        }
        // Compat scraping follows redirects and opens pages without asking.
        if !self.blocked_hosts.is_empty() && self.scrapling.security_mode == SecurityMode::Compat {
            return Err("blocked_hosts needs browser.scrapling.security_mode=safe".to_string());
        }
        Ok(())
    }

    fn sync_scrapling_projection(&mut self) {
        self.allow_loopback = self.scrapling.allow_loopback;
        self.max_bulk_concurrency = self.scrapling.max_bulk_concurrency;
    }

    /// `frame_density` held to 1..3; anything unusable (NaN) is the default.
    pub fn frame_density(&self) -> f64 {
        if self.frame_density.is_finite() {
            self.frame_density.clamp(1.0, 3.0)
        } else {
            DEFAULT_FRAME_DENSITY
        }
    }

    /// `live_view_max_kbps` held to 500..100000.
    pub fn live_view_max_kbps(&self) -> u64 {
        self.live_view_max_kbps.clamp(500, 100_000)
    }

    pub fn live_view_quality(&self) -> i64 {
        self.live_view_quality.clamp(1, 100) as i64
    }

    /// Clamp a caller-supplied timeout to the configured ceiling, defaulting
    /// when omitted.
    pub fn clamp_timeout(&self, requested: Option<u64>) -> u64 {
        requested
            .unwrap_or(self.default_timeout_ms)
            .min(self.max_timeout_ms)
    }
}

/// A proxy as Chromium takes it, `scheme://host:port`, from what a caller
/// or the operator wrote: the scheme and host lowercased, the scheme's
/// default port filled in (1080 for SOCKS), so `socks5://Relay` and
/// `socks5://relay:1080` name the same proxy. Refuses credentials, paths,
/// queries and fragments. Errors never repeat the input: a refused value
/// may hold a password.
pub fn normalize_proxy(raw: &str) -> Result<String, String> {
    const SHAPE: &str = "a proxy is scheme://host:port with scheme http, https, socks4 or socks5";
    let parsed = url::Url::parse(raw.trim()).map_err(|_| SHAPE.to_string())?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        "socks4" | "socks5" => 1080,
        _ => return Err(SHAPE.to_string()),
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(
            "proxy credentials are not supported: the browser worker does not answer a proxy's \
             login; use a proxy that needs none"
                .to_string(),
        );
    }
    if !matches!(parsed.path(), "" | "/") || parsed.query().is_some() || parsed.fragment().is_some()
    {
        return Err(SHAPE.to_string());
    }
    let host = match parsed.host() {
        // Only plain host names: Chromium's proxy string treats `;`, `,`
        // and `=` as separators, which a URL host may still contain.
        Some(url::Host::Domain(domain))
            if !domain.is_empty()
                && domain
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) =>
        {
            domain.to_ascii_lowercase()
        }
        Some(url::Host::Ipv4(ip)) => ip.to_string(),
        Some(url::Host::Ipv6(ip)) => format!("[{ip}]"),
        _ => return Err(SHAPE.to_string()),
    };
    let port = parsed.port().unwrap_or(default_port);
    if port == 0 {
        return Err(SHAPE.to_string());
    }
    Ok(format!("{scheme}://{host}:{port}"))
}

/// `allowed_proxies` as a list of strings. Any other shape (a single string, a
/// number, a list holding a non-string) is refused without repeating the value:
/// an entry may carry a password, and the error is logged.
fn proxy_list<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    let refused = || {
        serde::de::Error::custom(
            "allowed_proxies must be a list of proxy addresses (scheme://host:port)",
        )
    };
    match value {
        serde_json::Value::Array(items) => items
            .into_iter()
            .map(|item| match item {
                serde_json::Value::String(entry) => Ok(entry),
                _ => Err(refused()),
            })
            .collect(),
        _ => Err(refused()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let c = WorkerConfig::default();
        assert_eq!(c.engine, BrowserEngine::Chromium);
        assert_eq!(c.executable, "");
        assert_eq!(c.data_dir, "./data/browser");
        assert!(c.headless);
        assert_eq!(c.max_sessions, 4);
        assert_eq!(c.console_buffer, 500);
        assert_eq!(c.network_buffer, 500);
        assert_eq!(c.viewport_width, 1280);
        assert_eq!(c.viewport_height, 800);
        assert_eq!(c.live_view_quality(), 70);
        assert!(c.live_video);
        assert_eq!(c.default_timeout_ms, 30_000);
        assert_eq!(c.max_timeout_ms, 120_000);
        assert_eq!(c.inactive_after_ms, 1_800_000);
        assert_eq!(c.screenshot_quality, 60);
        assert_eq!(c.frame_density, 2.0);
        assert_eq!(c.allowed_schemes, vec!["http", "https", "file"]);
        assert_eq!(c.recordings_max_days, 7);
        assert_eq!(c.recordings_max_mb, 2_048);
        assert_eq!(c.max_snapshot_nodes, 2_000);
        assert_eq!(c.render_pdf_max_bytes, 47 * 1024 * 1024);
        assert!(c.default_origin_policy.is_none());
        assert!(c.origin_policies.is_none());
        assert!(c.allow_history_access);
        assert!(c.allow_cookie_import);
        assert!(!c.allow_attach);
        assert!(c.allowed_proxies.is_empty());
        assert_eq!(c.scrapling.security_mode, SecurityMode::Safe);
        assert_eq!(c.scrapling.chromium_executable, "");
        assert!(!c.scrapling.allow_loopback);
        assert_eq!(c.scrapling.defaults.impersonate, "chrome");
        assert!(c.scrapling.defaults.headless);
        assert!(!c.scrapling.defaults.network_idle);
        assert_eq!(c.scrapling.defaults.proxy, "");
        assert!(!c.scrapling.defaults.include_html);
        assert_eq!(c.scrapling.max_bulk_concurrency, 5);
        assert_eq!(c.scrapling.max_sessions, 8);
        assert_eq!(c.scrapling.session_idle_timeout_s, 900);
        assert_eq!(
            c.scrapling.adaptive_storage_path,
            "./data/scrapling/elements.db"
        );
        assert_eq!(c.scrapling.adaptive_max_bytes, 268_435_456);
        assert_eq!(c.scrapling.adaptive_quota(), Some(268_435_456));
    }

    #[test]
    fn compat_keeps_the_oracles_unbounded_adaptive_storage() {
        let config = ScraplingConfig {
            security_mode: SecurityMode::Compat,
            ..ScraplingConfig::default()
        };
        assert_eq!(config.adaptive_quota(), None);
    }

    #[test]
    fn json_roundtrip() {
        let c = WorkerConfig {
            headless: false,
            max_sessions: 2,
            ..WorkerConfig::default()
        };
        let back = WorkerConfig::from_json(&c.to_json()).unwrap();
        assert!(!back.headless);
        assert_eq!(back.max_sessions, 2);
    }

    #[test]
    fn from_json_fills_missing_with_defaults() {
        let v = serde_json::json!({ "max_sessions": 8 });
        let c = WorkerConfig::from_json(&v).unwrap();
        assert_eq!(c.max_sessions, 8);
        assert_eq!(c.console_buffer, 500);
    }

    /// Every engine's stored value holds the old setting, its default
    /// included: it is accepted and changes nothing.
    #[test]
    fn a_stored_live_view_is_accepted_and_not_read() {
        for old in ["screencast", "webrtc", "anything"] {
            let c = WorkerConfig::from_json(&serde_json::json!({ "live_view": old })).unwrap();
            assert!(c.live_video, "{old}");
            assert!(c.to_json().get("live_view").is_none());
        }
        let off = serde_json::json!({ "live_view": "webrtc", "live_video": false });
        assert!(!WorkerConfig::from_json(&off).unwrap().live_video);
    }

    #[test]
    fn engine_parses_lowercase_and_rejects_unknown() {
        let c = WorkerConfig::from_json(&serde_json::json!({ "engine": "lightpanda" })).unwrap();
        assert_eq!(c.engine, BrowserEngine::Lightpanda);
        assert_eq!(c.to_json()["engine"], "lightpanda");
        let c = WorkerConfig::from_json(&serde_json::json!({ "engine": "obscura" })).unwrap();
        assert_eq!(c.engine, BrowserEngine::Obscura);
        assert_eq!(c.to_json()["engine"], "obscura");
        let error =
            WorkerConfig::from_json(&serde_json::json!({ "engine": "firefox" })).unwrap_err();
        assert!(error.contains("unknown variant `firefox`"), "{error}");
    }

    #[test]
    fn from_json_accepts_wrapped_value() {
        let v = serde_json::json!({ "browser": { "headless": false } });
        let c = WorkerConfig::from_json(&v).unwrap();
        assert!(!c.headless);
    }

    #[test]
    fn from_json_parses_origin_and_surface_policies() {
        let config = WorkerConfig::from_json(&serde_json::json!({
            "default_origin_policy": {"access": "deny"},
            "origin_policies": {
                "example.com": {"access": "allow", "uploads": "deny"}
            },
            "allow_history_access": false,
            "allow_cookie_import": false
        }))
        .unwrap();

        let policy = origin_policy_for(&config, "https://example.com/path");
        assert!(policy.access);
        assert!(!policy.uploads);
        assert!(!config.allow_history_access);
        assert!(!config.allow_cookie_import);
    }

    #[test]
    fn nested_scrapling_values_parse_without_changing_interactive_values() {
        let value = serde_json::json!({
            "browser": {
                "headless": false,
                "max_sessions": 3,
                "scrapling": {
                    "allow_loopback": true,
                    "max_bulk_concurrency": 2,
                    "max_sessions": 7,
                    "session_idle_timeout_s": 45,
                    "adaptive_storage_path": "/tmp/scrapling-test.db",
                    "adaptive_max_bytes": 1024,
                    "defaults": {
                        "impersonate": "firefox",
                        "headless": false,
                        "network_idle": true,
                        "proxy": "http://proxy.test:8080",
                        "include_html": true
                    }
                }
            }
        });

        let config = WorkerConfig::from_json(&value).unwrap();
        assert!(!config.headless);
        assert_eq!(config.max_sessions, 3);
        assert!(config.scrapling.allow_loopback);
        assert_eq!(config.scrapling.max_bulk_concurrency, 2);
        assert_eq!(config.scrapling.max_sessions, 7);
        assert_eq!(config.scrapling.session_idle_timeout_s, 45);
        assert_eq!(
            config.scrapling.adaptive_storage_path,
            "/tmp/scrapling-test.db"
        );
        assert_eq!(config.scrapling.adaptive_max_bytes, 1024);
        assert_eq!(config.scrapling.defaults.impersonate, "firefox");
        assert!(!config.scrapling.defaults.headless);
        assert!(config.scrapling.defaults.network_idle);
        assert_eq!(config.scrapling.defaults.proxy, "http://proxy.test:8080");
        assert!(config.scrapling.defaults.include_html);
        assert!(config.allow_loopback);
        assert_eq!(config.max_bulk_concurrency, 2);
    }

    #[test]
    fn serialized_config_exposes_scrapling_settings_only_in_nested_block() {
        let value = WorkerConfig::default().to_json();
        assert!(value.get("scrapling").is_some());
        assert!(value.get("allow_loopback").is_none());
        assert!(value.get("max_bulk_concurrency").is_none());
    }

    #[test]
    fn startup_snapshot_owns_frozen_session_and_adaptive_values() {
        let mut config = WorkerConfig::default();
        config.scrapling.max_sessions = 6;
        config.scrapling.session_idle_timeout_s = 123;
        config.scrapling.adaptive_storage_path = "/tmp/first.db".to_string();

        let snapshot = config.scrapling.startup_snapshot();
        config.scrapling.max_sessions = 9;
        config.scrapling.session_idle_timeout_s = 456;
        config.scrapling.adaptive_storage_path = "/tmp/second.db".to_string();

        assert_eq!(snapshot.max_sessions, 6);
        assert_eq!(snapshot.session_idle_timeout_s, 123);
        assert_eq!(snapshot.adaptive_storage_path, "/tmp/first.db");
    }

    #[test]
    fn compat_is_explicitly_rejected_when_target_is_not_tier_one() {
        let mut config = WorkerConfig::default();
        config.scrapling.security_mode = SecurityMode::Compat;
        let error = config.validate_with_compat_support(false).unwrap_err();
        assert_eq!(
            error,
            "browser.scrapling.security_mode=compat is unsupported on this target; compat requires Tier-1 Linux x86_64 or aarch64"
        );
    }

    #[test]
    fn compat_validation_tracks_the_compiled_target() {
        let result = WorkerConfig::from_json(&serde_json::json!({
            "scrapling": {"security_mode": "compat"}
        }));
        if scrapling_compat_supported() {
            assert_eq!(
                result.unwrap().scrapling.security_mode,
                SecurityMode::Compat
            );
        } else {
            assert_eq!(
                result.unwrap_err(),
                "browser.scrapling.security_mode=compat is unsupported on this target; compat requires Tier-1 Linux x86_64 or aarch64"
            );
        }
    }

    #[test]
    fn safe_mode_is_accepted_on_every_target() {
        WorkerConfig::default()
            .validate_with_compat_support(false)
            .unwrap();
    }

    #[test]
    fn unknown_security_mode_is_rejected() {
        let error = WorkerConfig::from_json(&serde_json::json!({
            "scrapling": {"security_mode": "unsafe"}
        }))
        .unwrap_err();
        assert!(error.contains("unknown variant `unsafe`"), "{error}");
    }

    #[test]
    fn frame_density_parses_and_is_held_to_one_through_three() {
        let c = WorkerConfig::from_json(&serde_json::json!({ "frame_density": 2 })).unwrap();
        assert_eq!(c.frame_density(), 2.0);
        let c = WorkerConfig::from_json(&serde_json::json!({ "frame_density": 9.5 })).unwrap();
        assert_eq!(c.frame_density(), 3.0);
        let c = WorkerConfig::from_json(&serde_json::json!({ "frame_density": 0.25 })).unwrap();
        assert_eq!(c.frame_density(), 1.0);
        let c = WorkerConfig::from_json(&serde_json::json!({ "frame_density": 1 })).unwrap();
        assert_eq!(c.frame_density(), 1.0);
        let c = WorkerConfig::from_json(&serde_json::json!({})).unwrap();
        assert_eq!(c.frame_density(), 2.0);
        let c = WorkerConfig {
            frame_density: f64::NAN,
            ..WorkerConfig::default()
        };
        assert_eq!(c.frame_density(), 2.0);
    }

    #[test]
    fn clamp_timeout_defaults_and_ceils() {
        let c = WorkerConfig::default();
        assert_eq!(c.clamp_timeout(None), 30_000);
        assert_eq!(c.clamp_timeout(Some(5_000)), 5_000);
        assert_eq!(c.clamp_timeout(Some(600_000)), 120_000);
    }

    fn policy(access: OriginPolicyDecision) -> OriginPolicy {
        OriginPolicy {
            access: Some(access),
            ..OriginPolicy::default()
        }
    }

    #[test]
    fn origin_policy_exact_origin_precedes_host_and_default() {
        let config = WorkerConfig {
            default_origin_policy: Some(policy(OriginPolicyDecision::Deny)),
            origin_policies: Some(BTreeMap::from([
                (
                    "app.example.com".to_string(),
                    policy(OriginPolicyDecision::Deny),
                ),
                (
                    "https://app.example.com:8443".to_string(),
                    policy(OriginPolicyDecision::Allow),
                ),
            ])),
            ..WorkerConfig::default()
        };

        assert!(origin_policy_for(&config, "https://app.example.com:8443/a").access);
        assert!(!origin_policy_for(&config, "https://app.example.com/a").access);
        assert!(!origin_policy_for(&config, "https://other.example.com/a").access);
    }

    #[test]
    fn origin_policy_exact_origin_includes_port_and_scheme() {
        let config = WorkerConfig {
            origin_policies: Some(BTreeMap::from([(
                "https://app.example.com:8443".to_string(),
                policy(OriginPolicyDecision::Deny),
            )])),
            ..WorkerConfig::default()
        };

        assert!(!origin_policy_for(&config, "https://app.example.com:8443/a").access);
        assert!(origin_policy_for(&config, "https://app.example.com/a").access);
        assert!(origin_policy_for(&config, "http://app.example.com:8443/a").access);
    }

    #[test]
    fn origin_policy_bare_host_matches_any_scheme_or_port() {
        let config = WorkerConfig {
            origin_policies: Some(BTreeMap::from([(
                "app.example.com".to_string(),
                policy(OriginPolicyDecision::Deny),
            )])),
            ..WorkerConfig::default()
        };

        assert!(!origin_policy_for(&config, "https://app.example.com/a").access);
        assert!(!origin_policy_for(&config, "http://app.example.com:8080/a").access);
    }

    #[test]
    fn origin_policy_bare_host_is_case_insensitive() {
        let config = WorkerConfig {
            origin_policies: Some(BTreeMap::from([(
                "App.Example.com".to_string(),
                policy(OriginPolicyDecision::Deny),
            )])),
            ..WorkerConfig::default()
        };

        assert!(!origin_policy_for(&config, "https://app.example.com/a").access);
    }

    #[test]
    fn origin_policy_origin_drops_an_explicit_default_port() {
        let config = WorkerConfig {
            origin_policies: Some(BTreeMap::from([(
                "https://app.example.com:443".to_string(),
                policy(OriginPolicyDecision::Deny),
            )])),
            ..WorkerConfig::default()
        };

        assert!(!origin_policy_for(&config, "https://app.example.com/a").access);
    }

    #[test]
    fn origin_policy_unparseable_url_falls_back_to_default() {
        let config = WorkerConfig {
            default_origin_policy: Some(OriginPolicy {
                uploads: Some(OriginPolicyDecision::Deny),
                ..OriginPolicy::default()
            }),
            origin_policies: Some(BTreeMap::from([(
                "not a url".to_string(),
                OriginPolicy::default(),
            )])),
            ..WorkerConfig::default()
        };

        let resolved = origin_policy_for(&config, "not a url");
        assert!(resolved.access);
        assert!(resolved.downloads);
        assert!(!resolved.uploads);
        assert!(resolved.scripting);
    }

    #[test]
    fn omitted_policy_fields_default_to_allow() {
        let config = WorkerConfig {
            default_origin_policy: Some(OriginPolicy {
                access: Some(OriginPolicyDecision::Deny),
                ..OriginPolicy::default()
            }),
            ..WorkerConfig::default()
        };

        assert_eq!(
            origin_policy_for(&config, "https://example.com"),
            ResolvedOriginPolicy {
                access: false,
                downloads: true,
                uploads: true,
                scripting: true,
            }
        );
    }

    #[test]
    fn default_pdf_fits_the_sdk_message_with_room_for_the_envelope() {
        let bytes = WorkerConfig::default().render_pdf_max_bytes;
        let encoded = bytes.div_ceil(3) * 4;
        assert!(encoded + 1024 * 1024 < 64 * 1024 * 1024);
    }

    #[test]
    fn a_zero_pdf_render_limit_is_refused() {
        let error = WorkerConfig::from_json(&serde_json::json!({ "render_pdf_max_concurrent": 0 }))
            .expect_err("zero concurrency");
        assert!(error.contains("render_pdf_max_concurrent"), "{error}");
        let error = WorkerConfig::from_json(&serde_json::json!({ "render_pdf_timeout_ms": 0 }))
            .expect_err("zero timeout");
        assert!(error.contains("render_pdf_timeout_ms"), "{error}");
        let error = WorkerConfig::from_json(&serde_json::json!({ "render_pdf_max_bytes": 0 }))
            .expect_err("0 refuses every PDF");
        assert!(error.contains("render_pdf_max_bytes"), "{error}");
        let config = WorkerConfig::from_json(&serde_json::json!({ "render_pdf_max_bytes": 1024 }))
            .expect("a positive limit");
        assert_eq!(config.render_pdf_max_bytes, 1024);
    }

    #[test]
    fn schema_lists_fields() {
        let s = WorkerConfig::json_schema();
        let props = &s["properties"];
        assert!(props.get("engine").is_some());
        assert!(props.get("executable").is_some());
        assert!(props.get("headless").is_some());
        assert_eq!(props["frame_density"]["minimum"], 1.0);
        assert_eq!(props["frame_density"]["maximum"], 3.0);
        assert_eq!(props["frame_density"]["default"], 2.0);
        assert!(
            props["frame_density"]["description"]
                .as_str()
                .is_some_and(|d| d.contains("set 1"))
        );
        assert_eq!(props["render_pdf_max_bytes"]["minimum"], 1.0);
        assert_eq!(props["render_pdf_max_concurrent"]["minimum"], 1.0);
        assert_eq!(props["render_pdf_max_concurrent"]["default"], 2);
        assert_eq!(props["render_pdf_timeout_ms"]["minimum"], 1.0);
        assert_eq!(props["render_pdf_timeout_ms"]["default"], 90_000);
        assert!(props.get("allowed_schemes").is_some());
        assert!(props.get("default_origin_policy").is_some());
        assert!(props.get("origin_policies").is_some());
        assert!(props.get("allow_history_access").is_some());
        assert!(props.get("allow_cookie_import").is_some());
        let scrapling = &props["scrapling"];
        assert_eq!(
            scrapling["default"],
            serde_json::to_value(WorkerConfig::default().scrapling).unwrap()
        );
        assert_eq!(
            scrapling["allOf"][0]["$ref"],
            "#/definitions/ScraplingConfig"
        );
        let scrapling_properties = &s["definitions"]["ScraplingConfig"]["properties"];
        let names: std::collections::BTreeSet<_> = scrapling_properties
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "adaptive_max_bytes",
                "adaptive_storage_path",
                "allow_loopback",
                "chromium_executable",
                "defaults",
                "inject_guidance",
                "max_bulk_concurrency",
                "max_sessions",
                "security_mode",
                "session_idle_timeout_s",
            ])
        );
        assert!(props.get("allow_loopback").is_none());
        assert!(props.get("max_bulk_concurrency").is_none());
    }

    #[test]
    fn proxies_normalize_to_scheme_host_port() {
        assert_eq!(
            normalize_proxy("socks5://127.0.0.1:1080").unwrap(),
            "socks5://127.0.0.1:1080"
        );
        assert_eq!(
            normalize_proxy(" SOCKS5://Relay.Example ").unwrap(),
            "socks5://relay.example:1080"
        );
        assert_eq!(
            normalize_proxy("http://proxy.example/").unwrap(),
            "http://proxy.example:80"
        );
        assert_eq!(
            normalize_proxy("https://proxy.example:8443").unwrap(),
            "https://proxy.example:8443"
        );
        assert_eq!(
            normalize_proxy("socks4://[::1]:9050").unwrap(),
            "socks4://[::1]:9050"
        );
    }

    #[test]
    fn proxies_refuse_other_shapes_without_echoing_them() {
        for bad in [
            "",
            "relay.example:1080",
            "ftp://relay.example:21",
            "socks5://relay.example:1080/path",
            "http://proxy.example:3128?x=1",
            "http://proxy.example:3128#f",
            "socks5://:1080",
            "http://a;b:3128",
            "http://a=b,c:3128",
            "socks5://relay.example:0",
        ] {
            assert!(normalize_proxy(bad).is_err(), "{bad} should be refused");
        }
        for with_login in [
            "http://user:s3cret@proxy.example:3128",
            "socks5://s3cret@relay.example:1080",
            "http://:s3cret@proxy.example:3128",
        ] {
            let error = normalize_proxy(with_login).unwrap_err();
            assert!(error.contains("credentials"), "{error}");
            assert!(!error.contains("s3cret"), "{error}");
        }
    }

    #[test]
    fn allowed_proxies_are_checked_when_config_loads() {
        let ok = WorkerConfig::from_json(&serde_json::json!({
            "allowed_proxies": ["socks5://127.0.0.1:1080", "http://proxy.example:3128"]
        }))
        .unwrap();
        assert_eq!(ok.allowed_proxies.len(), 2);
        let error = WorkerConfig::from_json(&serde_json::json!({
            "allowed_proxies": ["socks5://127.0.0.1:1080", "http://user:s3cret@proxy.example:3128"]
        }))
        .unwrap_err();
        assert!(error.contains("allowed_proxies[1]"), "{error}");
        assert!(!error.contains("s3cret"), "{error}");
    }

    #[test]
    fn a_proxy_list_of_another_shape_is_refused_without_its_value() {
        for raw in [
            serde_json::json!({ "allowed_proxies": "socks5://user:hunter2@127.0.0.1:1080" }),
            serde_json::json!({ "allowed_proxies": ["socks5://127.0.0.1:1080", 7] }),
        ] {
            let error = serde_json::from_value::<WorkerConfig>(raw)
                .unwrap_err()
                .to_string();
            assert!(error.contains("allowed_proxies must be a list"), "{error}");
            assert!(!error.contains("hunter2"), "{error}");
        }
        let listed: WorkerConfig = serde_json::from_value(
            serde_json::json!({ "allowed_proxies": ["socks5://127.0.0.1:1080"] }),
        )
        .unwrap();
        assert_eq!(
            listed.allowed_proxies,
            vec!["socks5://127.0.0.1:1080".to_string()]
        );
    }

    #[test]
    fn chromium_provider_is_optional_and_checked() {
        let unset = WorkerConfig::from_json(&serde_json::json!({})).unwrap();
        assert_eq!(unset.chromium_provider, None);
        assert!(unset.to_json().get("chromium_provider").is_none());
        let set = WorkerConfig::from_json(&serde_json::json!({
            "chromium_provider": { "worker": "vendor" }
        }))
        .unwrap();
        let provider = set.chromium_provider.unwrap();
        assert_eq!(provider.worker, "vendor");
        assert_eq!(
            provider.timeout_ms,
            crate::chromium::provider::DEFAULT_TIMEOUT_MS
        );
        for bad in [
            serde_json::json!({ "chromium_provider": { "worker": "a::b" } }),
            serde_json::json!({ "chromium_provider": { "worker": "vendor", "timeout_ms": 10 } }),
            serde_json::json!({ "chromium_provider": { "worker": "vendor", "path": "/x" } }),
            serde_json::json!({ "chromium_provider": {} }),
        ] {
            assert!(WorkerConfig::from_json(&bad).is_err(), "{bad}");
        }
        let schema = WorkerConfig::json_schema().to_string();
        assert!(schema.contains("chromium_provider"), "{schema}");
    }

    #[test]
    fn blocked_hosts_are_refused_where_they_could_not_hold() {
        let read = |json: serde_json::Value| WorkerConfig::from_json(&json);
        assert!(WorkerConfig::default().blocked_hosts.is_empty());
        assert!(read(serde_json::json!({ "blocked_hosts": ["10.*", "*:3113"] })).is_ok());
        for bad in [
            serde_json::json!({ "blocked_hosts": ["a, MAP * b"] }),
            serde_json::json!({ "allowed_hosts": ["*.inside.example"] }),
            serde_json::json!({ "blocked_hosts": ["10.*"], "engine": "lightpanda" }),
            serde_json::json!({ "blocked_hosts": ["10.*"], "allow_attach": true }),
        ] {
            assert!(read(bad.clone()).is_err(), "{bad} should be refused");
        }
        let mut compat = WorkerConfig::default();
        compat.scrapling.security_mode = SecurityMode::Compat;
        assert_eq!(compat.validate_with_compat_support(true), Ok(()));
        compat.blocked_hosts = vec!["10.*".to_string()];
        let refused = compat.validate_with_compat_support(true).unwrap_err();
        assert!(refused.contains("security_mode=safe"), "{refused}");
    }
}
