//! Worker-side helper for a native app in the iii app (design:
//! `ide/projects/worker-native-ui/design.md` §2; authoring guide:
//! `workers/docs/sops/native-ui.md`).
//!
//! A worker declares a native app by registering **one** internal function,
//! `<ns>::native-ui`, which is both the descriptor (its metadata carries
//! `native_ui`) and the content function (`{path}` → `{content, hash,
//! size}`). The app finds it in `engine::functions::list`, fetches the
//! bundle, checks its sha256 against the descriptor, compiles it and runs it
//! in a QuickJS VM. This crate owns that contract:
//!
//! ```rust,ignore
//! use iii_native_ui::NativeUi;
//!
//! NativeUi::new("browser")
//!     .app("Browser", "globe", "The engine's browser: tabs, a live view of each page, its console and network.")
//!     .bundle(
//!         "browser/native.js",
//!         include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/native-ui/dist/native.js")),
//!     )
//!     .register(&iii);
//! ```
//!
//! The builder panics on what the app would refuse (a bad namespace, title,
//! icon, blurb or path, a bundle above 1 MiB), like `iii-console-ui`: an
//! authoring error should fail the first unit test, not log on a device.
//!
//! In development, `III_<NS>_NATIVE_UI_WATCH` (`1`/`true` = `native-ui/dist`,
//! or a directory) registers the function with `dev: true` from the start and
//! makes the worker check the built bundle every 250 ms; when it changes, the
//! served bytes swap and the function is registered again with the new hash,
//! which the app's dev poll picks up.
//!
//! A separate crate from `iii-console-ui` on purpose: the descriptor needs
//! sha256, and adding `sha2` there would change the `Cargo.lock` of every
//! worker that links it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;

/// The descriptor format this crate writes (`native_ui.v`).
pub const DESCRIPTOR_VERSION: u32 = 1;
/// The `v` of a descriptor with `replaces`: an iii app from before it refuses the whole descriptor.
pub const REPLACES_VERSION: u32 = 2;
/// The error code of a fetch for a path this worker does not serve.
pub const UNKNOWN_ASSET: &str = "UNKNOWN_NATIVE_UI_ASSET";
/// `limits.maxBundleBytes` of the catalogue: the app refuses a larger bundle.
pub const MAX_BUNDLE_BYTES: usize = 1024 * 1024;

const MAX_TITLE_CHARS: usize = 40;
const MAX_BLURB_CHARS: usize = 120;
const MAX_PATH_LEN: usize = 512;
const MAX_PAGE_CHARS: usize = 64;
const MAX_ICON_LEN: usize = 64;
/// `limits.maxWidgetsPerApp` and `limits.maxWidgetParams` of the catalogue.
const MAX_WIDGETS: usize = 24;
const MAX_WIDGET_PARAMS: usize = 12;
/// The catalogue that added widgets (`Widget`, `widget.v1`).
const WIDGET_CATALOG: u64 = 4;
const WIDGET_SIZES: [&str; 4] = ["S", "M", "L", "XL"];
const WIDGET_PLACES: [&str; 2] = ["dashboard", "context"];
const PARAM_KINDS: [&str; 6] = ["one", "many", "toggle", "text", "number", "from"];
/// The file `buildNativeUi` writes the widget declarations to, next to the bundle.
pub const WIDGETS_FILE: &str = "native.widgets.json";
/// `limits.maxMessagesPerApp` and `limits.maxMessageFunctions` of the catalogue.
const MAX_MESSAGES: usize = 24;
const MAX_MESSAGE_FUNCTIONS: usize = 32;
/// The catalogue that added messages of the Chat (`Message`).
const MESSAGE_CATALOG: u64 = 10;
/// The catalogue that added widgets of the Context (`places`, `context`): the same.
const CONTEXT_CATALOG: u64 = MESSAGE_CATALOG;
/// The file `buildNativeUi` writes the message declarations to, next to the bundle.
pub const MESSAGES_FILE: &str = "native.messages.json";
/// How often the dev watcher looks at the built bundle. Each look is one
/// `stat`; the file is read and hashed only when it may have changed.
const WATCH_POLL: Duration = Duration::from_millis(250);
/// A bundle whose mtime is this recent is read again even with the same size
/// and mtime: a filesystem with a coarse mtime cannot tell two same-size
/// writes within one tick apart (git's "racy" entries).
const RACY_WINDOW: Duration = Duration::from_secs(2);

/// Input of `<ns>::native-ui`: the app asks for the bundle by its path.
/// Transport fields the engine adds (`_caller_worker_id`) are ignored.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct NativeUiInput {
    /// The descriptor's `bundle.path` (e.g. `browser/native.js`).
    pub path: String,
}

/// Output of `<ns>::native-ui`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NativeUiContent {
    /// The bundle's JavaScript source, verbatim.
    pub content: String,
    /// sha256 of the UTF-8 bytes of `content`, lower-case hex.
    pub hash: String,
    /// Size of `content` in UTF-8 bytes.
    pub size: usize,
}

#[derive(Debug, Clone)]
struct AppInfo {
    title: String,
    icon: String,
    blurb: String,
}

/// Builder for a worker's native app. Construct with [`NativeUi::new`], give
/// it [`app`](NativeUi::app) and [`bundle`](NativeUi::bundle), then
/// [`register`](NativeUi::register). A worker that only has
/// [`messages`](NativeUi::messages) of the Chat, and no page anybody opens,
/// leaves `app` out.
pub struct NativeUi {
    ns: String,
    function_id: String,
    watch_env: String,
    watch_default_dir: PathBuf,
    app: Option<AppInfo>,
    bundle_path: Option<String>,
    source: Option<String>,
    asks: Asks,
    declared: Declared,
}

impl NativeUi {
    /// Starts a builder for namespace `ns` (the prefix of the worker's
    /// functions, `browser` in `browser::navigate`). Defaults: function
    /// `<ns>::native-ui`, watch env `III_<NS>_NATIVE_UI_WATCH`, watch dir
    /// `native-ui/dist` (relative to the worker's cwd), catalog 1.
    ///
    /// Panics unless `ns` matches `^[a-z0-9][a-z0-9_-]{0,63}$`.
    pub fn new(ns: impl Into<String>) -> Self {
        let ns = ns.into();
        validate_ns(&ns);
        let env_stem: String = ns
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect();
        Self {
            function_id: format!("{ns}::native-ui"),
            watch_env: format!("III_{env_stem}_NATIVE_UI_WATCH"),
            watch_default_dir: PathBuf::from("native-ui/dist"),
            ns,
            app: None,
            bundle_path: None,
            source: None,
            asks: Asks {
                catalog: 1,
                ..Asks::default()
            },
            declared: Declared::default(),
        }
    }

    /// The app as the hub, the toolbar, the palette and Settings show it:
    /// `title` (1–40 characters), a Lucide `icon` name in kebab-case, and a
    /// `blurb` (1–120 characters).
    pub fn app(
        mut self,
        title: impl Into<String>,
        icon: impl Into<String>,
        blurb: impl Into<String>,
    ) -> Self {
        let (title, icon, blurb) = (title.into(), icon.into(), blurb.into());
        validate_text("title", &title, MAX_TITLE_CHARS);
        validate_text("blurb", &blurb, MAX_BLURB_CHARS);
        validate_icon(&icon);
        self.app = Some(AppInfo { title, icon, blurb });
        self
    }

    /// The bundle (what `buildNativeUi` of `@iii-dev/native-ui/build` wrote,
    /// typically `include_str!`-embedded) and the path the app fetches it by:
    /// `[a-z0-9._/-]`, at most 512 bytes, ending in `.js`, first segment `<ns>`.
    pub fn bundle(mut self, path: impl Into<String>, source: impl Into<String>) -> Self {
        let (path, source) = (path.into(), source.into());
        validate_path(&self.ns, &path);
        validate_source(&source);
        self.bundle_path = Some(path);
        self.source = Some(source);
        self
    }

    /// The lowest catalogue version the bundle needs (default 1); an app with
    /// an older catalogue says "Needs a newer iii app".
    pub fn catalog(mut self, min: u32) -> Self {
        assert!(min >= 1, "native ui catalog version must be at least 1");
        self.asks.catalog = min;
        self
    }

    /// Catalogues before the one of [`catalog`](Self::catalog) that the bundle
    /// uses nothing of (catalogue 14), the same as `defineApp({ without })`. An
    /// app that draws 14 and not 13 yet opens `.catalog(14).without(&[13])`;
    /// one from before this, and one that draws neither, go by `catalog` alone.
    ///
    /// [`metadata`](Self::metadata) panics unless each is from 2 to the one before `catalog`.
    pub fn without(mut self, catalogs: &[u32]) -> Self {
        self.asks.without = catalogs.to_vec();
        self
    }

    /// The page (catalogue 14) that an address of the worker's own opens,
    /// `iii://<ns>/…` pressed in the Chat, a terminal or a note, with the
    /// address as its `uri` parameter. Without it an address does what it does
    /// in an app that knows nothing of the worker's.
    ///
    /// Panics on a name of no character or of more than 64.
    pub fn links(mut self, page: impl Into<String>) -> Self {
        let page = page.into();
        validate_text("links", &page, MAX_PAGE_CHARS);
        self.asks.links = Some(page);
        self
    }

    /// The worker's own UI takes the place of something the iii app has built
    /// in, by its key there (`storage`). The descriptor is then `v: 2`: an iii
    /// app that can't draw this UI's catalogue keeps its own and has only the
    /// worker's messages; one from before catalogue 10 refuses it whole.
    ///
    /// Panics on what is no key: `^[a-z][a-z0-9-]{0,31}$`. An app with nothing
    /// built in by that name reads the descriptor as any other.
    pub fn replaces(mut self, built_in: impl Into<String>) -> Self {
        let key = built_in.into();
        assert!(
            is_widget_key(&key),
            "native ui replaces '{key}' must match [a-z][a-z0-9-]{{0,31}}"
        );
        self.asks.replaces = Some(key);
        self
    }

    /// The app's widgets (catalogue 4): the declarations `buildNativeUi`
    /// wrote next to the bundle, typically
    /// `include_str!("../native-ui/dist/native.widgets.json")`. They go in the
    /// descriptor (`native_ui.widgets`), so the app lists them without the VM.
    /// An empty array means none.
    ///
    /// One of the Context (`places`, catalogue 10) says which function of the
    /// worker knows a conversation; without `dashboard` among its places it
    /// has no sizes, by which an app of an older catalogue leaves it out.
    ///
    /// Panics when the JSON is not a list of widget declarations (catalog.json
    /// `widget.declaration`), when a `from` parameter or `context` names a
    /// function outside `<ns>::`, or when a parameter's `sizes` are not some
    /// of the widget's sizes, in their order.
    pub fn widgets(mut self, json: &str) -> Self {
        let widgets = parse_widgets(&self.ns, json)
            .unwrap_or_else(|e| panic!("NativeUi::new(\"{}\").widgets: {e}", self.ns));
        self.declared.widgets = widgets;
        self
    }

    /// The worker's messages of the Chat (catalogue 10): the declarations
    /// `buildNativeUi` wrote next to the bundle, typically
    /// `include_str!("../native-ui/dist/native.messages.json")`. They go in
    /// the descriptor (`native_ui.messages`), so the app knows which calls to
    /// draw without the VM. An empty array means none.
    ///
    /// Panics when the JSON is not a list of message declarations
    /// (catalog.json `message.declaration`), or when one names a function
    /// outside `<ns>::`, or one that another already has.
    pub fn messages(mut self, json: &str) -> Self {
        self.declared.messages = parse_messages(&self.ns, json)
            .unwrap_or_else(|e| panic!("NativeUi::new(\"{}\").messages: {e}", self.ns));
        self
    }

    /// Overrides the hot-reload env var (default `III_<NS>_NATIVE_UI_WATCH`).
    pub fn watch_env(mut self, name: impl Into<String>) -> Self {
        self.watch_env = name.into();
        self
    }

    /// Overrides the directory polled when the env var is `1`/`true`
    /// (default `native-ui/dist`).
    pub fn watch_default_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.watch_default_dir = dir.into();
        self
    }

    /// The function this builder registers (`<ns>::native-ui`).
    pub fn function_id(&self) -> &str {
        &self.function_id
    }

    /// The function's metadata as the app reads it (`internal` and
    /// `native_ui`), for the bundle as given. Panics without `bundle`, and
    /// without `app` unless all it has is messages and widgets of the Context.
    pub fn metadata(&self) -> Value {
        let (app, path, source) = self.parts();
        metadata(
            app,
            &self.asks,
            path,
            &BundleState::of(source.to_string(), false, self.declared.clone()),
        )
    }

    fn parts(&self) -> (Option<&AppInfo>, &str, &str) {
        let app = self.app.as_ref();
        assert!(
            app.is_some() || self.asks.replaces.is_none(),
            "NativeUi::new(\"{}\").replaces needs .app(title, icon, blurb): what takes a built-in's place opens",
            self.ns
        );
        assert!(
            app.is_some() || self.declared.only_in_conversations(),
            "NativeUi::new(\"{}\") needs .app(title, icon, blurb): only a worker with nothing but messages and widgets of the Context goes without",
            self.ns
        );
        let Asks {
            catalog, without, ..
        } = &self.asks;
        assert!(
            without.iter().all(|n| (2..*catalog).contains(n)),
            "NativeUi::new(\"{}\").without({without:?}): only catalogues from 2 to the one before {catalog}",
            self.ns
        );
        let (Some(path), Some(source)) = (self.bundle_path.as_deref(), self.source.as_deref())
        else {
            panic!("NativeUi::new(\"{}\") needs .bundle(path, source)", self.ns)
        };
        (app, path, source)
    }

    /// Registers `<ns>::native-ui` (internal, with the descriptor in its
    /// metadata) and, when the watch env var is set, starts the dev poller.
    /// Call once, after the worker's own functions. Must run inside a tokio
    /// runtime when the watcher is enabled.
    ///
    /// Panics as [`metadata`](Self::metadata) does.
    pub fn register(self, iii: &Arc<IIIClient>) -> NativeUiHandle {
        let (app, path, source) = self.parts();
        // With the watch on, the bundle may change under the app from the first look: the descriptor says
        // `dev: true` from the start, so the app polls it before the first rebuild too.
        let watch = watch_target(&self.watch_env, &self.watch_default_dir);
        let state = BundleState::of(source.to_string(), watch.is_some(), self.declared.clone());
        let served = Arc::new(Served {
            path: path.to_string(),
            state: RwLock::new(state.clone()),
        });
        let spec = Arc::new(Spec {
            function_id: self.function_id.clone(),
            ns: self.ns.clone(),
            app: app.cloned(),
            path: path.to_string(),
            asks: self.asks.clone(),
        });
        let function = register_content_function(iii, &spec, &served, &state);
        tracing::info!(
            function = spec.function_id,
            path = spec.path,
            hash = state.hash,
            size = state.size,
            "registered native ui"
        );
        let handle = NativeUiHandle {
            function_id: spec.function_id.clone(),
            served: served.clone(),
            function: Arc::new(Mutex::new(Some(function))),
        };
        if let Some(dir) = watch {
            spawn_watcher(iii.clone(), spec, served, handle.function.clone(), dir);
        }
        handle
    }
}

/// What [`NativeUi::register`] returns: the registration, kept so the dev
/// watcher can replace it and the worker can drop it.
pub struct NativeUiHandle {
    function_id: String,
    served: Arc<Served>,
    function: Arc<Mutex<Option<FunctionRef>>>,
}

impl NativeUiHandle {
    /// `<ns>::native-ui`.
    pub fn function_id(&self) -> &str {
        &self.function_id
    }

    /// The sha256 of the bundle served now.
    pub async fn hash(&self) -> String {
        self.served.state.read().await.hash.clone()
    }

    /// Unregisters the function (the app drops the app's VM at its next probe).
    pub fn unregister(&self) {
        if let Some(function) = self
            .function
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            function.unregister();
        }
    }
}

struct Spec {
    function_id: String,
    ns: String,
    app: Option<AppInfo>,
    path: String,
    asks: Asks,
}

/// What the descriptor asks of the iii app, whatever the bundle is now.
#[derive(Debug, Clone, Default)]
struct Asks {
    catalog: u32,
    without: Vec<u32>,
    replaces: Option<String>,
    links: Option<String>,
}

/// What the build declared beside the bundle, as the descriptor carries it (None: nothing of it).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Declared {
    widgets: Option<Value>,
    messages: Option<Value>,
}

impl Declared {
    /// It has something, and all of it is drawn in a conversation or beside one.
    fn only_in_conversations(&self) -> bool {
        let widgets = self.widgets.as_ref().and_then(Value::as_array);
        let on_dashboard = |w: &Value| w.get("sizes").is_some();
        (self.messages.is_some() || widgets.is_some())
            && !widgets.is_some_and(|all| all.iter().any(on_dashboard))
    }

    /// The files next to a rebuilt bundle, which may have changed with it: no file is none, and one that can't be read
    /// or isn't valid keeps what `self` has.
    async fn reload(self, ns: &str, bundle: &Path) -> Self {
        type Parse = fn(&str, &str) -> Result<Option<Value>, String>;
        async fn one(
            ns: &str,
            file: PathBuf,
            parse: Parse,
            previous: Option<Value>,
        ) -> Option<Value> {
            let json = tokio::fs::read_to_string(&file).await.ok()?;
            parse(ns, &json).unwrap_or_else(|e| {
                tracing::warn!(file = %file.display(), error = %e, "native ui declarations not reloaded");
                previous
            })
        }
        let beside = |name| bundle.with_file_name(name);
        Self {
            widgets: one(ns, beside(WIDGETS_FILE), parse_widgets, self.widgets).await,
            messages: one(ns, beside(MESSAGES_FILE), parse_messages, self.messages).await,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BundleState {
    content: String,
    hash: String,
    size: usize,
    dev: bool,
    declared: Declared,
}

impl BundleState {
    fn of(content: String, dev: bool, declared: Declared) -> Self {
        Self {
            hash: sha256_hex(&content),
            size: content.len(),
            content,
            dev,
            declared,
        }
    }
}

/// The bundle behind the function, swapped in place by the dev watcher.
struct Served {
    path: String,
    state: RwLock<BundleState>,
}

impl Served {
    async fn content_for(&self, path: &str) -> Result<NativeUiContent, Error> {
        if path != self.path {
            return Err(Error::Remote {
                code: UNKNOWN_ASSET.to_string(),
                message: format!(
                    "'{path}' is not this worker's native ui bundle (expected '{}')",
                    self.path
                ),
                stacktrace: None,
            });
        }
        let state = self.state.read().await;
        Ok(NativeUiContent {
            content: state.content.clone(),
            hash: state.hash.clone(),
            size: state.size,
        })
    }
}

/// sha256 of the UTF-8 bytes of `content`, lower-case hex (`bundle.hash`).
pub fn sha256_hex(content: &str) -> String {
    Sha256::digest(content.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn metadata(app: Option<&AppInfo>, asks: &Asks, path: &str, state: &BundleState) -> Value {
    let mut native_ui = json!({
        "v": if asks.replaces.is_some() { REPLACES_VERSION } else { DESCRIPTOR_VERSION },
        "bundle": { "path": path, "hash": state.hash, "size": state.size },
        "catalog": asks.catalog,
        "dev": state.dev,
    });
    if let Some(key) = &asks.replaces {
        native_ui["replaces"] = json!(key);
    }
    // An app from before these two goes by `catalog`, and opens no address of a worker's.
    if !asks.without.is_empty() {
        native_ui["without"] = json!(asks.without);
    }
    if let Some(page) = &asks.links {
        native_ui["links"] = json!(page);
    }
    if let Some(app) = app {
        native_ui["app"] = json!({ "title": app.title, "icon": app.icon, "blurb": app.blurb });
    }
    // Apps before widgets, or before messages, read the descriptor field by field and ignore these keys.
    if let Some(widgets) = &state.declared.widgets {
        native_ui["widgets"] = widgets.clone();
    }
    if let Some(messages) = &state.declared.messages {
        native_ui["messages"] = messages.clone();
    }
    json!({ "internal": true, "native_ui": native_ui })
}

/// The widget declarations of `json` (what `buildNativeUi` wrote), checked:
/// `None` for an empty list.
fn parse_widgets(ns: &str, json: &str) -> Result<Option<Value>, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    let list = value
        .as_array()
        .ok_or("not a JSON array of widget declarations")?;
    if list.len() > MAX_WIDGETS {
        return Err(format!("at most {MAX_WIDGETS} widgets, got {}", list.len()));
    }
    let mut ids = std::collections::HashSet::new();
    for w in list {
        let id = w["id"]
            .as_str()
            .filter(|id| is_widget_key(id))
            .ok_or_else(|| format!("a widget id must match [a-z][a-z0-9-]{{0,31}}: {}", w["id"]))?;
        if !ids.insert(id) {
            return Err(format!("widget \"{id}\" appears twice"));
        }
        let text = |key: &str, max: usize, min: usize| -> Result<(), String> {
            let n = w[key].as_str().map(|s| s.chars().count());
            match n {
                Some(n) if n >= min && n <= max => Ok(()),
                _ => Err(format!(
                    "widget \"{id}\": {key} must be {min} to {max} characters"
                )),
            }
        };
        text("title", MAX_TITLE_CHARS, 1)?;
        text("blurb", MAX_BLURB_CHARS, 0)?;
        if !w["icon"].as_str().is_some_and(is_icon) {
            return Err(format!(
                "widget \"{id}\": icon must be a Lucide name in kebab-case"
            ));
        }
        let sizes: Vec<&str> = w["sizes"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let ordered: Vec<&str> = WIDGET_SIZES
            .iter()
            .copied()
            .filter(|s| sizes.contains(s))
            .collect();
        let in_context = in_context(ns, id, w)?;
        if in_context && !in_places(w, "dashboard") {
            // By that an app of an older catalogue leaves it out.
            if w.get("sizes").is_some() || w.get("size").is_some() {
                return Err(format!(
                    "widget \"{id}\": sizes are for the dashboard, which isn't one of its places"
                ));
            }
        } else {
            if sizes.is_empty() || ordered != sizes {
                return Err(format!(
                    "widget \"{id}\": sizes must be some of S, M, L, XL, in that order"
                ));
            }
            if !w["size"].as_str().is_some_and(|s| sizes.contains(&s)) {
                return Err(format!("widget \"{id}\": size must be one of its sizes"));
            }
        }
        let least = if in_context {
            CONTEXT_CATALOG
        } else {
            WIDGET_CATALOG
        };
        if !w["catalog"].as_u64().is_some_and(|c| c >= least) {
            return Err(format!("widget \"{id}\": catalog must be {least} or more"));
        }
        let params = w["params"]
            .as_array()
            .ok_or_else(|| format!("widget \"{id}\": params must be a list"))?;
        if params.len() > MAX_WIDGET_PARAMS {
            return Err(format!(
                "widget \"{id}\": at most {MAX_WIDGET_PARAMS} params"
            ));
        }
        for p in params {
            let key = p["key"]
                .as_str()
                .filter(|k| is_widget_key(k))
                .ok_or_else(|| {
                    format!("widget \"{id}\": a param key must match [a-z][a-z0-9-]{{0,31}}")
                })?;
            let kind = p["kind"].as_str().unwrap_or_default();
            if !PARAM_KINDS.contains(&kind) {
                return Err(format!(
                    "widget \"{id}\" param \"{key}\": unknown kind \"{kind}\""
                ));
            }
            if kind == "from" {
                let own = format!("{ns}::");
                if !p["fn"].as_str().is_some_and(|f| f.starts_with(&own)) {
                    return Err(format!(
                        "widget \"{id}\" param \"{key}\": fn must be a function of {ns} ({own}…)"
                    ));
                }
            }
            // Shown only at these sizes: some of the widget's, in its order.
            if let Some(given) = p.get("sizes") {
                // Every entry a string, or none at all.
                let given: Vec<&str> = given
                    .as_array()
                    .and_then(|a| a.iter().map(Value::as_str).collect())
                    .unwrap_or_default();
                let ordered: Vec<&str> = sizes
                    .iter()
                    .copied()
                    .filter(|s| given.contains(s))
                    .collect();
                if given.is_empty() || ordered != given {
                    return Err(format!(
                        "widget \"{id}\" param \"{key}\": sizes must be some of the widget's sizes ({}), in that order",
                        sizes.join(" ")
                    ));
                }
            }
        }
    }
    Ok((!list.is_empty()).then_some(value))
}

fn in_places(widget: &Value, place: &str) -> bool {
    match widget["places"].as_array() {
        Some(places) => places.iter().any(|p| p == place),
        None => place == "dashboard",
    }
}

/// Whether widget `id` stands in the Context too, with what it asks there checked.
fn in_context(ns: &str, id: &str, w: &Value) -> Result<bool, String> {
    let there = in_places(w, "context");
    if let Some(places) = w.get("places") {
        let named: Vec<&str> = (places.as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .collect();
        let known = WIDGET_PLACES.iter().copied().filter(|p| named.contains(p));
        if named.is_empty() || known.collect::<Vec<_>>() != named {
            return Err(format!(
                "widget \"{id}\": places must be some of dashboard, context, in that order"
            ));
        }
    }
    let of_it = &w["context"];
    if there != of_it.is_object() {
        return Err(format!(
            "widget \"{id}\": context goes with the place context, and only with it"
        ));
    }
    if there {
        let what = format!("widget \"{id}\" context");
        let whole = |key: &str| Value::Array(of_it.get(key).cloned().into_iter().collect());
        own_functions(ns, &what, "of", &whole("of"), 1)?;
        own_functions(ns, &what, "on", &whole("on"), 0)?;
        own_functions(ns, &what, "reads", &of_it["reads"], 0)?;
    }
    Ok(there)
}

/// The functions a declaration names in `key`, at least `least` of them, each one of the worker's own.
fn own_functions<'a>(
    ns: &str,
    what: &str,
    key: &str,
    named: &'a Value,
    least: usize,
) -> Result<Vec<&'a str>, String> {
    let named = named.as_array().map_or(&[][..], Vec::as_slice);
    if named.len() < least || named.len() > MAX_MESSAGE_FUNCTIONS {
        return Err(format!(
            "{what}: {key} must name {least} to {MAX_MESSAGE_FUNCTIONS} functions"
        ));
    }
    let own = format!("{ns}::");
    let named: Vec<&str> = (named.iter().map(|f| f.as_str().unwrap_or_default())).collect();
    let other = named
        .iter()
        .find(|f| f.len() <= own.len() || !f.starts_with(&own));
    match other {
        Some(other) => Err(format!(
            "{what}: {key} must be functions of {ns} ({own}…), got \"{other}\""
        )),
        None => Ok(named),
    }
}

/// The message declarations of `json` (what `buildNativeUi` wrote), checked:
/// `None` for an empty list.
fn parse_messages(ns: &str, json: &str) -> Result<Option<Value>, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    let list = value
        .as_array()
        .ok_or("not a JSON array of message declarations")?;
    if list.len() > MAX_MESSAGES {
        return Err(format!(
            "at most {MAX_MESSAGES} messages, got {}",
            list.len()
        ));
    }
    let mut ids: Vec<&str> = Vec::new();
    let mut taken: Vec<&str> = Vec::new();
    for message in list {
        let id = message["id"].as_str().unwrap_or_default();
        if !is_widget_key(id) {
            return Err(format!(
                "a message needs an id of [a-z][a-z0-9-]{{0,31}}, got \"{id}\""
            ));
        }
        if ids.contains(&id) {
            return Err(format!("message \"{id}\" appears twice"));
        }
        ids.push(id);
        let what = format!("message \"{id}\"");
        let functions =
            |key: &str, least: usize| own_functions(ns, &what, key, &message[key], least);
        functions("reads", 0)?;
        for function in functions("of", 1)? {
            if taken.contains(&function) {
                return Err(format!(
                    "message \"{id}\": {function} already has a message"
                ));
            }
            taken.push(function);
        }
        if !matches!(message["when"].as_str(), Some("done" | "started")) {
            return Err(format!("message \"{id}\": when is done or started"));
        }
        if message["catalog"].as_u64().unwrap_or_default() < MESSAGE_CATALOG {
            return Err(format!(
                "message \"{id}\": catalog must be {MESSAGE_CATALOG} or more"
            ));
        }
    }
    Ok((!list.is_empty()).then_some(value))
}

fn is_widget_key(key: &str) -> bool {
    let mut chars = key.chars();
    key.len() <= 32
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn is_icon(icon: &str) -> bool {
    !icon.is_empty()
        && icon.len() <= MAX_ICON_LEN
        && icon.split('-').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

fn register_content_function(
    iii: &IIIClient,
    spec: &Spec,
    served: &Arc<Served>,
    state: &BundleState,
) -> FunctionRef {
    let served = served.clone();
    iii.register_function(
        spec.function_id.clone(),
        RegisterFunction::new_async(move |input: NativeUiInput| {
            let served = served.clone();
            async move { served.content_for(&input.path).await }
        })
        .description(format!(
            "Serve the {} worker's native app bundle for the iii app.",
            spec.ns
        ))
        // App plumbing, not an API for agents or other workers.
        .metadata(metadata(spec.app.as_ref(), &spec.asks, &spec.path, state)),
    )
}

fn validate_ns(ns: &str) {
    let mut chars = ns.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok =
        chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    assert!(
        first_ok && rest_ok && ns.len() <= 64,
        "native ui namespace '{ns}' must match ^[a-z0-9][a-z0-9_-]{{0,63}}$"
    );
}

fn validate_text(what: &str, text: &str, max: usize) {
    let n = text.chars().count();
    assert!(
        n >= 1 && n <= max && !text.trim().is_empty(),
        "native ui app {what} must have 1 to {max} characters, got {n}: '{text}'"
    );
}

fn validate_icon(icon: &str) {
    assert!(
        is_icon(icon),
        "native ui app icon '{icon}' must be a Lucide name in kebab-case (globe, refresh-cw)"
    );
}

fn validate_path(ns: &str, path: &str) {
    assert!(
        !path.is_empty() && path.len() <= MAX_PATH_LEN,
        "native ui bundle path '{path}' must have 1 to {MAX_PATH_LEN} bytes"
    );
    assert!(
        !path.starts_with('/'),
        "native ui bundle path '{path}' must not start with '/'"
    );
    for segment in path.split('/') {
        assert!(
            !segment.is_empty() && segment != "." && segment != "..",
            "native ui bundle path '{path}' has an empty, '.' or '..' segment"
        );
        assert!(
            segment
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c)),
            "native ui bundle path '{path}' has characters outside [a-z0-9._/-]"
        );
    }
    assert!(
        path.ends_with(".js"),
        "native ui bundle path '{path}' must end with '.js'"
    );
    assert!(
        path.split('/').next() == Some(ns),
        "native ui bundle path '{path}' must start with '{ns}/'"
    );
}

fn validate_source(source: &str) {
    assert!(!source.is_empty(), "native ui bundle is empty");
    assert!(
        source.len() <= MAX_BUNDLE_BYTES,
        "native ui bundle has {} bytes, above the app's {MAX_BUNDLE_BYTES}",
        source.len()
    );
}

fn watch_target(env: &str, default_dir: &Path) -> Option<PathBuf> {
    parse_watch_target(&std::env::var(env).ok()?, default_dir)
}

fn parse_watch_target(raw: &str, default_dir: &Path) -> Option<PathBuf> {
    if raw.is_empty() || raw == "0" || raw.eq_ignore_ascii_case("false") {
        return None;
    }
    if raw == "1" || raw.eq_ignore_ascii_case("true") {
        return Some(default_dir.to_path_buf());
    }
    let path = PathBuf::from(raw);
    // A built .js file means its directory.
    if path.extension().is_some_and(|ext| ext == "js") {
        return Some(path.parent().map(PathBuf::from).unwrap_or_default());
    }
    Some(path)
}

/// What the watcher compares before it reads the bundle: its size and mtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

/// Whether the bundle must be read and hashed: a first look, a new size or
/// mtime, no mtime at all, or an mtime too recent to trust.
fn needs_read(previous: Option<&Stamp>, stamp: &Stamp, now: SystemTime) -> bool {
    let Some(modified) = stamp.modified else {
        return true;
    };
    if previous != Some(stamp) {
        return true;
    }
    // A clock that went back, or an mtime in the future, reads as recent.
    now.duration_since(modified)
        .map_or(true, |age| age < RACY_WINDOW)
}

/// The dev watcher's view of the built bundle: a `stat` per look, a read and
/// a hash only when [`needs_read`] says so.
struct Watch {
    file: PathBuf,
    last: Option<Stamp>,
    /// Reads so far (the tests check the cheap path).
    reads: u64,
}

impl Watch {
    fn new(file: PathBuf) -> Self {
        Self {
            file,
            last: None,
            reads: 0,
        }
    }

    /// The next bundle to serve, when the file changed to one the app would
    /// take and its hash differs from `current_hash`.
    async fn next(&mut self, current_hash: &str) -> Option<BundleState> {
        let Ok(meta) = tokio::fs::metadata(&self.file).await else {
            self.last = None;
            return None;
        };
        let stamp = Stamp {
            len: meta.len(),
            modified: meta.modified().ok(),
        };
        if !needs_read(self.last.as_ref(), &stamp, SystemTime::now()) {
            return None;
        }
        self.last = Some(stamp);
        self.reads += 1;
        poll_once(&self.file, current_hash).await
    }
}

/// Reads the built bundle; the next state when it changed and the app would
/// take it, `None` otherwise (missing, unchanged, empty, too large).
async fn poll_once(file: &Path, current_hash: &str) -> Option<BundleState> {
    let next = tokio::fs::read_to_string(file).await.ok()?;
    if next.is_empty() {
        return None;
    }
    if next.len() > MAX_BUNDLE_BYTES {
        tracing::warn!(
            file = %file.display(),
            size = next.len(),
            "native ui bundle above the app's limit; not served"
        );
        return None;
    }
    let state = BundleState::of(next, true, Declared::default());
    (state.hash != current_hash).then_some(state)
}

/// Dev-loop hot reload: on a new bundle, swap the served bytes, then register
/// the function again with `dev: true` and the new hash. The SDK refuses a
/// second registration of a live id, so the previous one goes first.
fn spawn_watcher(
    iii: Arc<IIIClient>,
    spec: Arc<Spec>,
    served: Arc<Served>,
    function: Arc<Mutex<Option<FunctionRef>>>,
    dir: PathBuf,
) {
    let file_name = spec
        .path
        .rsplit('/')
        .next()
        .unwrap_or("native.js")
        .to_string();
    let mut watch = Watch::new(dir.join(file_name));
    tokio::spawn(async move {
        tracing::info!(file = %watch.file.display(), "native ui watch enabled: hot reload on rebuild");
        loop {
            tokio::time::sleep(WATCH_POLL).await;
            let current = served.state.read().await.hash.clone();
            let Some(mut next) = watch.next(&current).await else {
                continue;
            };
            let declared = served.state.read().await.declared.clone();
            next.declared = declared.reload(&spec.ns, &watch.file).await;
            *served.state.write().await = next.clone();
            let mut slot = function.lock().unwrap_or_else(|e| e.into_inner());
            let Some(previous) = slot.take() else {
                // The worker unregistered the app; stop watching.
                return;
            };
            previous.unregister();
            *slot = Some(register_content_function(&iii, &spec, &served, &next));
            tracing::info!(
                function = spec.function_id,
                hash = next.hash,
                size = next.size,
                "native ui re-registered (hot reload)"
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUNDLE: &str = "(()=>{globalThis.x=1})();";

    fn browser() -> NativeUi {
        NativeUi::new("browser")
            .app(
                "Browser",
                "globe",
                "The engine's browser: tabs, a live view of each page, its console and network.",
            )
            .bundle("browser/native.js", BUNDLE)
    }

    #[test]
    fn defaults_derive_from_the_namespace() {
        let ui = NativeUi::new("browser");
        assert_eq!(ui.function_id(), "browser::native-ui");
        assert_eq!(ui.watch_env, "III_BROWSER_NATIVE_UI_WATCH");
        assert_eq!(ui.watch_default_dir, PathBuf::from("native-ui/dist"));
        assert_eq!(ui.asks.catalog, 1);

        let ui = NativeUi::new("ios-simulator");
        assert_eq!(ui.function_id(), "ios-simulator::native-ui");
        assert_eq!(ui.watch_env, "III_IOS_SIMULATOR_NATIVE_UI_WATCH");
    }

    #[test]
    fn overrides_replace_the_defaults() {
        let ui = NativeUi::new("demo")
            .watch_env("DEMO_WATCH")
            .watch_default_dir("web/out")
            .catalog(2);
        assert_eq!(ui.watch_env, "DEMO_WATCH");
        assert_eq!(ui.watch_default_dir, PathBuf::from("web/out"));
        assert_eq!(ui.asks.catalog, 2);
    }

    #[test]
    fn metadata_is_the_descriptor_the_app_reads() {
        let meta = browser().metadata();
        assert_eq!(
            meta,
            json!({
                "internal": true,
                "native_ui": {
                    "v": 1,
                    "app": {
                        "title": "Browser",
                        "icon": "globe",
                        "blurb": "The engine's browser: tabs, a live view of each page, its console and network.",
                    },
                    "bundle": { "path": "browser/native.js", "hash": sha256_hex(BUNDLE), "size": BUNDLE.len() },
                    "catalog": 1,
                    "dev": false,
                }
            })
        );
    }

    /// The descriptors an iii app is held to (`vectors/message.json`): this crate writes those of `v` 1 and 2 alike.
    #[test]
    fn a_descriptor_that_replaces_a_built_in_is_v2() {
        let vectors: Value = serde_json::from_str(include_str!(
            "../../../packages/native-ui/vectors/message.json"
        ))
        .unwrap();
        let mut seen = 0;
        for case in vectors["descriptors"].as_array().unwrap() {
            let want = &case["descriptor"];
            // What this crate never writes: a replaces with v 1, one that is no key, and a v nobody knows.
            let replaces = want["replaces"].as_str();
            if replaces.is_some() != (want["v"] == 2) || want["app"] != true {
                continue;
            }
            seen += 1;
            let mut ui = browser().catalog(want["catalog"].as_u64().unwrap() as u32);
            if want["messages"] == 1 {
                ui = ui.messages(MESSAGES);
            }
            if let Some(key) = replaces {
                ui = ui.replaces(key);
            }
            let is = &ui.metadata()["native_ui"];
            for key in ["v", "replaces", "catalog"] {
                assert_eq!(is.get(key), want.get(key), "{}: {key}", case["name"]);
            }
            assert!(is.get("app").is_some());
        }
        assert_eq!(seen, 6);
    }

    /// What a published iii app asks of a descriptor: it knows `catalog` alone.
    fn published_opens(native_ui: &Value, draws: u64) -> bool {
        native_ui["catalog"].as_u64().unwrap() <= draws
    }

    #[test]
    fn a_catalogue_out_of_its_turn_is_asked_for_without_the_one_before() {
        let ui = browser()
            .catalog(14)
            .without(&[13])
            .replaces("storage")
            .metadata();
        let is = &ui["native_ui"];
        assert_eq!(is["catalog"], 14);
        assert_eq!(is["without"], json!([13]));
        for draws in [10, 11, 12, 13] {
            assert!(!published_opens(is, draws), "one that draws {draws}");
        }
        assert!(published_opens(is, 14));
        // Nothing of it in any other descriptor.
        let plain = browser().catalog(14).without(&[]).metadata();
        assert!(plain["native_ui"].get("without").is_none());
        assert!(plain["native_ui"].get("links").is_none());
    }

    #[test]
    fn without_names_only_what_is_before_the_catalogue() {
        for (catalog, without) in [(14, 14), (14, 15), (14, 1), (14, 0), (1, 2)] {
            let asks = || browser().without(&[without]).catalog(catalog).metadata();
            assert!(
                std::panic::catch_unwind(asks).is_err(),
                "{catalog} without {without}"
            );
        }
    }

    #[test]
    fn an_address_of_the_workers_own_has_a_page() {
        let meta = browser().links("open").metadata();
        assert_eq!(meta["native_ui"]["links"], "open");
        assert_eq!(meta["native_ui"]["v"], 1);
        assert!(std::panic::catch_unwind(|| browser().links("")).is_err());
    }

    #[test]
    #[should_panic(expected = "must match [a-z][a-z0-9-]{0,31}")]
    fn replaces_that_is_no_key_panics() {
        let _ = browser().replaces("Storage app");
    }

    #[test]
    #[should_panic(expected = ".replaces needs .app")]
    fn replaces_without_an_app_panics() {
        let _ = NativeUi::new("browser")
            .bundle("browser/native.js", BUNDLE)
            .messages(MESSAGES)
            .replaces("storage")
            .metadata();
    }

    const WIDGETS: &str = r#"[{"id":"machine","title":"Machine","icon":"cpu","blurb":"","sizes":["S","M","XL"],"size":"M","catalog":4,
      "params":[{"key":"metrics","kind":"many","label":"Metrics","default":["cpu"],"options":[{"value":"cpu","label":"CPU"}]},
                {"key":"volume","kind":"from","label":"Volume","default":"","fn":"browser::volumes"},
                {"key":"layout","kind":"toggle","label":"Grid","default":false,"sizes":["M","XL"]}]}]"#;

    #[test]
    fn widgets_go_in_the_descriptor() {
        let meta = browser().widgets(WIDGETS).metadata();
        let widgets = &meta["native_ui"]["widgets"];
        assert_eq!(widgets[0]["id"], "machine");
        assert_eq!(widgets[0]["params"][1]["fn"], "browser::volumes");
        assert_eq!(widgets[0]["params"][2]["sizes"], json!(["M", "XL"]));
        // The rest of the descriptor is what it was: an app before widgets reads it the same.
        assert_eq!(meta["native_ui"]["v"], 1);
        assert_eq!(meta["native_ui"]["catalog"], 1);
        // An empty list is no widgets at all.
        let meta = browser().widgets("[]").metadata();
        assert!(meta["native_ui"].get("widgets").is_none());
    }

    #[test]
    fn invalid_widgets_are_refused() {
        let cases = [
            ("{}", "not a JSON array"),
            (r#"[{"id":"Bad"}]"#, "widget id must match"),
            (
                r#"[{"id":"a","title":"A","icon":"box","blurb":"","sizes":["M","S"],"size":"M","catalog":4,"params":[]}]"#,
                "in that order",
            ),
            (
                r#"[{"id":"a","title":"A","icon":"box","blurb":"","sizes":["S"],"size":"L","catalog":4,"params":[]}]"#,
                "size must be one of its sizes",
            ),
            (
                r#"[{"id":"a","title":"A","icon":"box","blurb":"","sizes":["S"],"size":"S","catalog":3,"params":[]}]"#,
                "catalog must be 4",
            ),
            (
                r#"[{"id":"a","title":"A","icon":"box","blurb":"","sizes":["S"],"size":"S","catalog":4,"params":[{"key":"x","kind":"from","fn":"other::list"}]}]"#,
                "fn must be a function of browser",
            ),
            (
                r#"[{"id":"a","title":"A","icon":"box","blurb":"","sizes":["S"],"size":"S","catalog":4,"params":[{"key":"x","kind":"slider"}]}]"#,
                "unknown kind",
            ),
            (
                r#"[{"id":"a","title":"A","icon":"box","blurb":"","sizes":["S","M"],"size":"S","catalog":4,"params":[{"key":"x","kind":"toggle","sizes":["L"]}]}]"#,
                "param \"x\": sizes must be some of the widget's sizes (S M), in that order",
            ),
            (
                r#"[{"id":"a","title":"A","icon":"box","blurb":"","sizes":["S","M"],"size":"S","catalog":4,"params":[{"key":"x","kind":"toggle","sizes":["M","S"]}]}]"#,
                "in that order",
            ),
            (
                r#"[{"id":"a","title":"A","icon":"box","blurb":"","sizes":["S","M"],"size":"S","catalog":4,"params":[{"key":"x","kind":"toggle","sizes":[]}]}]"#,
                "sizes must be some",
            ),
            (
                r#"[{"id":"a","title":"A","icon":"box","blurb":"","sizes":["S","M"],"size":"S","catalog":4,"params":[{"key":"x","kind":"toggle","sizes":["M","M"]}]}]"#,
                "sizes must be some",
            ),
        ];
        for (json, error) in cases {
            let err = parse_widgets("browser", json).unwrap_err();
            assert!(err.contains(error), "{json}: {err}");
        }
    }

    /// Widget "a" with the rest of its declaration.
    fn widget(rest: &str) -> String {
        format!(
            r#"[{{"id":"a","title":"A","icon":"box","blurb":"","catalog":10,"params":[]{rest}}}]"#
        )
    }

    const BESIDE: &str = r#","places":["context"],"context":{"of":"browser::sessions::tabs","on":"browser::on-tabs","pip":true,"reads":["browser::state"]}"#;

    #[test]
    fn a_widget_of_the_context_goes_in_as_it_is() {
        let both = widget(&format!(
            r#"{},"sizes":["M"],"size":"M""#,
            BESIDE.replace(r#"["context"]"#, r#"["dashboard","context"]"#)
        ));
        for json in [widget(BESIDE), both.clone()] {
            let meta = browser().widgets(&json).metadata();
            assert_eq!(
                meta["native_ui"]["widgets"],
                serde_json::from_str::<Value>(&json).unwrap()
            );
        }
        // Nobody opens a page of a worker that is only in conversations.
        let bare = |json: &str| {
            NativeUi::new("browser")
                .bundle("browser/native.js", BUNDLE)
                .widgets(json)
        };
        let meta = bare(&widget(BESIDE)).metadata();
        assert!(meta["native_ui"].get("app").is_none());
        assert!(std::panic::catch_unwind(|| bare(&both).metadata()).is_err());
    }

    #[test]
    fn a_wrong_widget_of_the_context_is_refused() {
        let with = |from: &str, to: &str| {
            assert!(BESIDE.contains(from), "{from}");
            widget(&BESIDE.replace(from, to))
        };
        for (json, error) in [
            (with(r#"["context"]"#, "[]"), "places must be some of"),
            (
                with(r#"["context"]"#, r#"["context","dashboard"]"#),
                "in that order",
            ),
            (with(r#"["context"]"#, r#"["dashboard"]"#), "only with it"),
            (
                widget(r#","places":["context"]"#),
                "context goes with the place context",
            ),
            (
                with(r#""of":"browser::sessions::tabs","#, ""),
                "of must name 1",
            ),
            (
                with("browser::sessions::tabs", "other::tabs"),
                "of must be functions of browser",
            ),
            (
                with("browser::on-tabs", "other::on"),
                "on must be functions",
            ),
            (with("browser::state", "other::state"), "reads must be"),
            (
                widget(&format!(r#"{BESIDE},"sizes":["M"],"size":"M""#)),
                "sizes are for the dashboard",
            ),
            (
                widget(BESIDE).replace(r#""catalog":10"#, r#""catalog":9"#),
                "catalog must be 10",
            ),
        ] {
            let err = parse_widgets("browser", &json).unwrap_err();
            assert!(err.contains(error), "{json}: {err}");
        }
    }

    #[test]
    #[should_panic(expected = "widgets: not JSON")]
    fn widgets_panic_on_garbage() {
        let _ = browser().widgets("nope");
    }

    const MESSAGES: &str = r#"[
        { "id": "tab", "of": ["browser::open", "browser::navigate"], "when": "done", "catalog": 10 },
        { "id": "run", "of": ["browser::run"], "when": "started", "catalog": 11, "reads": ["browser::state"] }
    ]"#;

    #[test]
    fn messages_go_in_the_descriptor_beside_the_app() {
        let meta = browser().messages(MESSAGES).metadata();
        assert_eq!(
            meta["native_ui"]["messages"],
            serde_json::from_str::<Value>(MESSAGES).unwrap()
        );
        assert_eq!(meta["native_ui"]["app"]["title"], "Browser");
        assert_eq!(meta["native_ui"]["catalog"], 1);
        let none = browser().messages("[]").metadata();
        assert!(none["native_ui"].get("messages").is_none());
    }

    #[test]
    fn a_worker_with_only_messages_has_no_app_to_open() {
        let meta = NativeUi::new("browser")
            .bundle("browser/native.js", BUNDLE)
            .messages(MESSAGES)
            .metadata();
        assert_eq!(meta["internal"], true);
        assert!(meta["native_ui"].get("app").is_none());
        assert_eq!(meta["native_ui"]["bundle"]["path"], "browser/native.js");
    }

    #[test]
    fn invalid_messages_are_refused() {
        let one = |of: &str, rest: &str| format!(r#"[{{ "id": "a", "of": {of}, {rest} }}]"#);
        let whole = r#""when": "done", "catalog": 10"#;
        for (json, expected) in [
            ("{}".to_string(), "not a JSON array"),
            (r#"[{ "id": "A" }]"#.into(), "needs an id"),
            (one("[]", whole), "of must name 1 to 32 functions"),
            (
                one(r#"["storage::putObject"]"#, whole),
                "of must be functions of browser",
            ),
            (
                one(r#"["browser::"]"#, whole),
                "of must be functions of browser",
            ),
            (
                one(
                    r#"["browser::open"]"#,
                    &format!(r#""reads": ["storage::get"], {whole}"#),
                ),
                "reads must be functions of browser",
            ),
            (
                one(r#"["browser::open", "browser::open"]"#, whole),
                "already has a message",
            ),
            (
                one(r#"["browser::open"]"#, r#""catalog": 10"#),
                "when is done or started",
            ),
            (
                one(r#"["browser::open"]"#, r#""when": "done", "catalog": 9"#),
                "catalog must be 10 or more",
            ),
            (
                format!(
                    r#"[{0}, {0}]"#,
                    r#"{ "id": "a", "of": ["browser::open"], "when": "done", "catalog": 10 }"#
                ),
                "appears twice",
            ),
        ] {
            let err = parse_messages("browser", &json).unwrap_err();
            assert!(err.contains(expected), "{json}: {err}");
        }
    }

    #[tokio::test]
    async fn a_rebuild_brings_its_declarations() {
        let dir = std::env::temp_dir().join(format!("native-ui-declared-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bundle = dir.join("native.js");
        let had = Declared {
            widgets: parse_widgets("browser", WIDGETS).unwrap(),
            messages: None,
        };
        std::fs::write(dir.join(MESSAGES_FILE), MESSAGES).unwrap();
        std::fs::write(dir.join(WIDGETS_FILE), "nope").unwrap();
        let now = had.clone().reload("browser", &bundle).await;
        assert_eq!(now.widgets, had.widgets, "what isn't valid keeps the last");
        assert_eq!(now.messages.as_ref().unwrap()[0]["id"], "tab");
        std::fs::remove_file(dir.join(MESSAGES_FILE)).unwrap();
        assert_eq!(now.reload("browser", &bundle).await.messages, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_hash_is_sha256sum_of_the_utf8_bytes() {
        // Vectors from `printf '…' | sha256sum`.
        assert_eq!(
            sha256_hex(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex("iii — ✓ native"),
            "78568b522f7c117c28cea9d8931ac0ae9c379117abea3790bf0d045320ba16b1"
        );
        let state = BundleState::of("iii — ✓ native".to_string(), false, Declared::default());
        assert_eq!(state.size, "iii — ✓ native".len());
        assert_eq!(state.size, 18);
    }

    fn served(content: &str) -> Served {
        Served {
            path: "browser/native.js".to_string(),
            state: RwLock::new(BundleState::of(
                content.to_string(),
                false,
                Declared::default(),
            )),
        }
    }

    #[tokio::test]
    async fn serves_the_bundle_with_its_hash_and_size() {
        let out = served(BUNDLE)
            .content_for("browser/native.js")
            .await
            .unwrap();
        assert_eq!(
            out,
            NativeUiContent {
                content: BUNDLE.to_string(),
                hash: sha256_hex(BUNDLE),
                size: BUNDLE.len(),
            }
        );
    }

    /// A bundle built with `shortChildren` has its letters as they are, not
    /// as `\u2019`: the answer carries its bytes unchanged, and counts and
    /// hashes them, not its characters.
    #[tokio::test]
    async fn sends_letters_outside_ascii_as_the_bytes_they_were() {
        let bundle = "x(\"It isn’t many… · 日本 🙂\u{1b}\u{2028} \\uD83D\");\n";
        let out = served(bundle)
            .content_for("browser/native.js")
            .await
            .unwrap();
        let sent = serde_json::to_vec(&out).unwrap();
        let got: Value = serde_json::from_slice(&sent).unwrap();
        let content = got["content"].as_str().unwrap();
        assert_eq!(content.as_bytes(), bundle.as_bytes());
        assert_eq!(got["size"], bundle.len());
        assert!(bundle.len() > bundle.chars().count());
        assert_eq!(got["hash"], sha256_hex(content));
    }

    #[tokio::test]
    async fn refuses_other_paths_with_the_unknown_asset_code() {
        let err = served(BUNDLE)
            .content_for("browser/other.js")
            .await
            .unwrap_err();
        match err {
            Error::Remote { code, message, .. } => {
                assert_eq!(code, UNKNOWN_ASSET);
                assert!(message.contains("browser/other.js"));
                assert!(message.contains("browser/native.js"));
            }
            other => panic!("expected a remote error, got {other:?}"),
        }
    }

    #[test]
    fn the_input_ignores_engine_metadata() {
        let input: NativeUiInput = serde_json::from_value(json!({
            "path": "browser/native.js",
            "_caller_worker_id": "00000000-0000-4000-8000-000000000002",
        }))
        .unwrap();
        assert_eq!(input.path, "browser/native.js");
    }

    #[tokio::test]
    async fn the_watcher_swaps_only_on_a_new_valid_bundle() {
        let dir = std::env::temp_dir().join(format!("iii-native-ui-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("native.js");
        assert_eq!(
            poll_once(&file, "").await,
            None,
            "a missing file is no change"
        );

        std::fs::write(&file, BUNDLE).unwrap();
        assert_eq!(
            poll_once(&file, &sha256_hex(BUNDLE)).await,
            None,
            "same bytes, same hash"
        );

        std::fs::write(&file, "(()=>{})();").unwrap();
        let next = poll_once(&file, &sha256_hex(BUNDLE)).await.unwrap();
        assert_eq!(next.hash, sha256_hex("(()=>{})();"));
        assert!(next.dev);
        let ui = browser();
        let meta = metadata(ui.app.as_ref(), &ui.asks, "browser/native.js", &next);
        assert_eq!(meta["native_ui"]["dev"], json!(true));
        assert_eq!(meta["native_ui"]["bundle"]["hash"], json!(next.hash));

        std::fs::write(&file, "").unwrap();
        assert_eq!(
            poll_once(&file, "x").await,
            None,
            "an empty file is a build in progress"
        );
        std::fs::write(&file, "x".repeat(MAX_BUNDLE_BYTES + 1)).unwrap();
        assert_eq!(poll_once(&file, "x").await, None, "too large for the app");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_watcher_reads_only_when_the_bundle_may_have_changed() {
        let now = SystemTime::now();
        let old = Stamp {
            len: 10,
            modified: Some(now - Duration::from_secs(60)),
        };
        assert!(needs_read(None, &old, now), "the first look reads");
        assert!(
            !needs_read(Some(&old), &old, now),
            "same size and old mtime"
        );
        let bigger = Stamp { len: 11, ..old };
        assert!(needs_read(Some(&old), &bigger, now), "a new size");
        let touched = Stamp {
            modified: Some(now - Duration::from_secs(30)),
            ..old
        };
        assert!(needs_read(Some(&old), &touched, now), "a new mtime");
        let recent = Stamp {
            len: 10,
            modified: Some(now - Duration::from_millis(500)),
        };
        assert!(
            needs_read(Some(&recent), &recent, now),
            "a recent mtime is not trusted"
        );
        let future = Stamp {
            len: 10,
            modified: Some(now + Duration::from_secs(5)),
        };
        assert!(
            needs_read(Some(&future), &future, now),
            "an mtime ahead of the clock"
        );
        let no_mtime = Stamp {
            len: 10,
            modified: None,
        };
        assert!(
            needs_read(Some(&no_mtime), &no_mtime, now),
            "no mtime: always read"
        );
    }

    #[tokio::test]
    async fn the_watcher_stats_before_it_reads() {
        let dir = std::env::temp_dir().join(format!("iii-native-ui-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("native.js");
        let mut watch = Watch::new(file.clone());
        assert_eq!(watch.next("").await, None, "no file yet");
        assert_eq!(watch.reads, 0);

        std::fs::write(&file, BUNDLE).unwrap();
        let settled = SystemTime::now() - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(settled)
            .unwrap();
        let first = watch.next("").await.unwrap();
        assert_eq!(first.hash, sha256_hex(BUNDLE));
        assert_eq!(watch.reads, 1);
        for _ in 0..3 {
            assert_eq!(watch.next(&first.hash).await, None);
        }
        assert_eq!(watch.reads, 1, "an unchanged, settled file is only stat-ed");

        std::fs::write(&file, "(()=>{globalThis.v=2})();").unwrap();
        let second = watch.next(&first.hash).await.unwrap();
        assert_eq!(second.hash, sha256_hex("(()=>{globalThis.v=2})();"));
        assert_eq!(watch.reads, 2);
        // Still recent: read again, but the same hash is no reload.
        assert_eq!(watch.next(&second.hash).await, None);
        assert_eq!(watch.reads, 3);

        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            watch.next(&second.hash).await,
            None,
            "a rebuild in progress"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parse_watch_target_conventions() {
        let dist = Path::new("native-ui/dist");
        assert_eq!(parse_watch_target("", dist), None);
        assert_eq!(parse_watch_target("0", dist), None);
        assert_eq!(parse_watch_target("FALSE", dist), None);
        assert_eq!(parse_watch_target("1", dist), Some(dist.to_path_buf()));
        assert_eq!(parse_watch_target("true", dist), Some(dist.to_path_buf()));
        assert_eq!(parse_watch_target("out", dist), Some(PathBuf::from("out")));
        assert_eq!(
            parse_watch_target("out/native.js", dist),
            Some(PathBuf::from("out"))
        );
    }

    #[test]
    fn accepts_the_limits_exactly() {
        let ns = "a".repeat(64);
        let _ = NativeUi::new(&ns);
        let _ = NativeUi::new("9-lives_ok");
        let title = "t".repeat(40);
        let blurb = "b".repeat(120);
        let _ = NativeUi::new("demo").app(title, "refresh-cw", blurb);
        let path = format!("demo/{}.js", "p".repeat(MAX_PATH_LEN - 8));
        assert_eq!(path.len(), MAX_PATH_LEN);
        let _ = NativeUi::new("demo").bundle(path, "x".repeat(MAX_BUNDLE_BYTES));
    }

    #[test]
    #[should_panic(expected = "must match ^[a-z0-9][a-z0-9_-]{0,63}$")]
    fn uppercase_namespace_panics() {
        let _ = NativeUi::new("Browser");
    }

    #[test]
    #[should_panic(expected = "must match")]
    fn leading_dash_namespace_panics() {
        let _ = NativeUi::new("-browser");
    }

    #[test]
    #[should_panic(expected = "must match")]
    fn long_namespace_panics() {
        let _ = NativeUi::new("a".repeat(65));
    }

    #[test]
    #[should_panic(expected = "title must have 1 to 40 characters")]
    fn long_title_panics() {
        let _ = NativeUi::new("demo").app("t".repeat(41), "globe", "Blurb.");
    }

    #[test]
    #[should_panic(expected = "title must have 1 to 40 characters")]
    fn blank_title_panics() {
        let _ = NativeUi::new("demo").app("  ", "globe", "Blurb.");
    }

    #[test]
    #[should_panic(expected = "blurb must have 1 to 120 characters")]
    fn long_blurb_panics() {
        let _ = NativeUi::new("demo").app("Demo", "globe", "b".repeat(121));
    }

    #[test]
    #[should_panic(expected = "kebab-case")]
    fn camel_case_icon_panics() {
        let _ = NativeUi::new("demo").app("Demo", "refreshCw", "Blurb.");
    }

    #[test]
    #[should_panic(expected = "must start with 'browser/'")]
    fn path_outside_the_namespace_panics() {
        let _ = NativeUi::new("browser").bundle("state/native.js", BUNDLE);
    }

    #[test]
    #[should_panic(expected = "must end with '.js'")]
    fn path_without_js_panics() {
        let _ = NativeUi::new("browser").bundle("browser/native.mjs", BUNDLE);
    }

    #[test]
    #[should_panic(expected = "outside [a-z0-9._/-]")]
    fn uppercase_path_panics() {
        let _ = NativeUi::new("browser").bundle("browser/Native.js", BUNDLE);
    }

    #[test]
    #[should_panic(expected = "'.' or '..' segment")]
    fn dotdot_path_panics() {
        let _ = NativeUi::new("browser").bundle("browser/../native.js", BUNDLE);
    }

    #[test]
    #[should_panic(expected = "must not start with '/'")]
    fn absolute_path_panics() {
        let _ = NativeUi::new("browser").bundle("/browser/native.js", BUNDLE);
    }

    #[test]
    #[should_panic(expected = "must have 1 to 512 bytes")]
    fn long_path_panics() {
        let _ =
            NativeUi::new("demo").bundle(format!("demo/{}.js", "p".repeat(MAX_PATH_LEN)), BUNDLE);
    }

    #[test]
    #[should_panic(expected = "bundle is empty")]
    fn empty_bundle_panics() {
        let _ = NativeUi::new("browser").bundle("browser/native.js", "");
    }

    #[test]
    #[should_panic(expected = "above the app's 1048576")]
    fn large_bundle_panics() {
        let _ =
            NativeUi::new("browser").bundle("browser/native.js", "x".repeat(MAX_BUNDLE_BYTES + 1));
    }

    #[test]
    #[should_panic(expected = "catalog version must be at least 1")]
    fn catalog_zero_panics() {
        let _ = NativeUi::new("demo").catalog(0);
    }

    #[test]
    #[should_panic(expected = "needs .app(title, icon, blurb)")]
    fn metadata_without_app_panics() {
        let _ = NativeUi::new("demo")
            .bundle("demo/native.js", BUNDLE)
            .metadata();
    }

    #[test]
    #[should_panic(expected = "needs .bundle(path, source)")]
    fn metadata_without_bundle_panics() {
        let _ = NativeUi::new("demo")
            .app("Demo", "globe", "Blurb.")
            .metadata();
    }
}
