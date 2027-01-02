//! The `provider::anthropic::stream` iii function (spec § Provider stream
//! contract): write AssistantMessageEvent frames as JSON text messages into
//! the router-owned channel, terminal done/error last, then close.
use crate::config::config_from_resolve;
use crate::errors::classify_bus_error;
use crate::request::{BodyArgs, build_body, build_headers};
use crate::sse::synthetic_error_event;
use crate::thinking::{build_thinking_config, prefix_mismatch, requested};
use crate::upstream::{UpstreamArgs, spawn_upstream};
use crate::wire::cache::{cache_enabled, cache_ttl, messages_cache_ttl};
use crate::wire::tools::refuse_unforceable;
use crate::{router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::channels::open_sink;
use llm_router::chat::relay::FrameSink;
use llm_router::chat::speed::{SpeedDecision, StandardFallback, decide_speed};
use llm_router::provider_scaffold::aborts::{AbortGuard, StreamAborts};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::provider_scaffold::http::require_local;
use llm_router::provider_scaffold::pump::{PING_INTERVAL, pump, pump_abortable, send_event};
use llm_router::types::events::ErrorKind;
use llm_router::types::router::{ProviderStreamInput, ProviderStreamOutput};
use serde_json::{Value, json};

const CAPTURE_DIR_ENV: &str = "PROVIDER_ANTHROPIC_CAPTURE_DIR";

pub fn make_stream(
    iii: IIIClient,
    http: reqwest::Client,
    cache: ScaffoldCache,
    aborts: StreamAborts,
) -> impl Fn(ProviderStreamInput) -> BoxFuture<'static, Result<ProviderStreamOutput, Error>>
+ Send
+ Sync
+ 'static {
    move |input: ProviderStreamInput| {
        let (iii, http, cache, aborts) = (iii.clone(), http.clone(), cache.clone(), aborts.clone());
        Box::pin(async move {
            // Register BEFORE the first await: an abort landing while the sink
            // opens must latch, not hit an unknown id. The RAII guard
            // deregisters on every exit — early returns and an executor
            // cancelling this future mid-await alike.
            let abort_reg = input
                .resolution_key
                .as_ref()
                .map(|rid| aborts.register(rid));
            crate::wire::format::refuse_unsendable(input.response_format.as_ref())?;
            refuse_unforceable(input.tool_choice.as_ref(), &input.model)?;
            let sink = open_sink(&iii, &input.writer_ref).await?;
            run_stream_call(&iii, http, &cache, abort_reg.as_ref(), input, sink.as_ref()).await;
            sink.close();
            // ProviderStreamOutput (spec § stream contract)
            Ok(ProviderStreamOutput { ok: true })
        })
    }
}

async fn run_stream_call(
    iii: &IIIClient,
    http: reqwest::Client,
    cache: &ScaffoldCache,
    abort_reg: Option<&AbortGuard>,
    input: ProviderStreamInput,
    sink: &dyn FrameSink,
) {
    let model = input.model.clone();

    let mut warnings = Vec::new();

    // Token + resolve are cached (ScaffoldCache): zero engine round trips
    // on the hot path within the TTL. An auth-classified resolve failure
    // drops the cache so the next attempt re-resolves fresh — retrying
    // stays the router's job.
    let token = cache.load_token(iii, state::STATE_SCOPE).await;
    let resolved = match cache
        .resolve(
            iii,
            crate::PROVIDER_ID,
            token.as_deref(),
            Some(crate::register::CREDENTIAL_ENV_VAR),
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let kind = classify_bus_error(&e);
            if kind == ErrorKind::AuthExpired {
                cache.invalidate();
            }
            let _ = send_event(
                sink,
                &synthetic_error_event(
                    &format!("router::provider::resolve failed: {e}"),
                    &model,
                    kind,
                ),
            );
            return;
        }
    };
    let cfg = match config_from_resolve(&model, input.max_output_tokens, &resolved) {
        Ok(c) => c,
        Err(e) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(&e.to_string(), &model, ErrorKind::Permanent),
            );
            return;
        }
    };
    if let Err(refused) = require_local(input.local_only, &cfg.api_url) {
        let _ = send_event(
            sink,
            &synthetic_error_event(&refused, &model, ErrorKind::Permanent),
        );
        return;
    }

    // model_meta is a hint, never source of truth (spec): absent → the
    // catalog is authoritative. Adaptive thinking needs no budget data, so
    // a missing record costs nothing on the request path.
    let model_meta = match input.model_meta {
        Some(m) => Some(m),
        None => router_client::models_get(iii, &model).await,
    };
    let thinking_build = match build_thinking_config(
        requested(input.thinking_level, input.provider_options.as_ref()),
        model_meta.as_ref(),
    ) {
        Ok(build) => build,
        Err(refused) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(&refused, &model, ErrorKind::Permanent),
            );
            return;
        }
    };
    warnings.extend(thinking_build.warnings);
    // Fast mode: only where the catalog row (or, without one, the curated
    // list) offers it; anything else runs at standard speed with a warning.
    let speed = match decide_speed(
        input.provider_options.as_ref(),
        &cfg.model,
        model_meta.as_ref(),
        |speed| speed == llm_router::chat::speed::FAST && crate::curated::supports_fast(&cfg.model),
    ) {
        SpeedDecision::Standard => None,
        SpeedDecision::Route(speed) => Some(speed),
        SpeedDecision::Unsupported { warning } => {
            warnings.push(warning);
            None
        }
    };
    // Refused before the sink opened when this model cannot take a forced call.
    let tool_choice = input.tool_choice.clone();

    // Defense in depth: never POST an empty messages array — Anthropic rejects
    // it with a 400 ("messages: at least one message is required"). Surface a
    // clear provider error frame instead of a cryptic upstream failure. The
    // harness/context-manager guards make this unreachable in practice.
    if input.messages.is_empty() {
        let _ = send_event(
            sink,
            &synthetic_error_event(
                "refusing to call anthropic with an empty messages array \
                 (messages: at least one message is required)",
                &model,
                ErrorKind::Permanent,
            ),
        );
        return;
    }

    let body = build_body(
        &BodyArgs {
            model: cfg.model.clone(),
            max_tokens: cfg.max_tokens,
            system_prompt: input.system_prompt.unwrap_or_default(),
            system_sections: input.system_sections,
            messages: input.messages,
            tools: input.tools.unwrap_or_default(),
            tool_choice,
            thinking: thinking_build.config,
            effort: thinking_build.effort,
            response_format: input.response_format,
            speed: speed.clone(),
            prefix_mismatch: prefix_mismatch(),
            cache_enabled: cache_enabled(),
            cache_ttl: cache_ttl(),
            messages_cache_ttl: messages_cache_ttl(),
        },
        &mut warnings,
    );
    let headers = build_headers(&cfg, &body);
    // The standard retry's headers come from its own body, so a preview beta
    // only the fast route needed does not ride along.
    let standard_fallback = speed
        .as_deref()
        .and_then(|speed| StandardFallback::without(&body, "speed", speed))
        .map(|fallback| {
            let headers = build_headers(&cfg, &fallback.body);
            fallback.with_headers(headers)
        });

    // Aborted while we were setting up — never start the upstream request.
    if abort_reg.is_some_and(|g| g.is_fired()) {
        return;
    }
    capture(
        std::env::var(CAPTURE_DIR_ENV).ok(),
        input.session_id.as_deref(),
        &headers,
        &body,
    );
    let rx = spawn_upstream(
        http,
        UpstreamArgs {
            api_url: cfg.api_url.clone(),
            session_id: input.session_id,
            model,
            body,
            headers,
            warnings,
            standard_fallback,
        },
    );
    let kind = match abort_reg {
        Some(g) => pump_abortable(rx, sink, PING_INTERVAL, g.watch()).await,
        None => pump(rx, sink, PING_INTERVAL).await,
    };
    // An upstream auth terminal means the cached credential was rotated
    // out from under us: drop the cache so the next attempt re-resolves.
    if kind == Some(ErrorKind::AuthExpired) {
        cache.invalidate();
    }
}

/// `PROVIDER_ANTHROPIC_CAPTURE_DIR`: append each sent request, as
/// `{conversation_id, headers: {anthropic-beta}, request}`, to
/// `<dir>/<escaped session id>.jsonl` for offline prefix diffing. Auth headers are
/// never written; requests without a session (the summarizer) are skipped.
/// Only an absolute `dir` is used: a relative one resolves against the
/// worker's cwd, the crate dir inside the repo. Empty counts as unset.
// ponytail: blocking std::fs append on the request path; debug-only knob.
fn capture(
    dir: Option<String>,
    session_id: Option<&str>,
    headers: &[(&'static str, String)],
    body: &Value,
) {
    let Some(dir) = dir.filter(|d| !d.is_empty()) else {
        return;
    };
    if !std::path::Path::new(&dir).is_absolute() {
        static WARNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        WARNED.get_or_init(
            || tracing::warn!(%dir, "{CAPTURE_DIR_ENV} is not an absolute path; capture is off"),
        );
        return;
    }
    let Some(sid) = session_id else {
        return;
    };
    // Caller-supplied: every byte outside [a-z0-9.-] (`_` and uppercase
    // included) becomes `_xx`, so distinct ids never share a file, even on a
    // case-insensitive filesystem, and no separator survives;
    // the `.jsonl` suffix keeps even an empty or all-dot id inside `dir`.
    let file: String = sid
        .bytes()
        .map(|b| {
            if b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("_{b:02x}")
            }
        })
        .collect();
    let beta: serde_json::Map<String, Value> = headers
        .iter()
        .filter(|(k, _)| *k == "anthropic-beta")
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
    let line = format!(
        "{}\n",
        json!({ "conversation_id": sid, "headers": beta, "request": body })
    );
    let path = std::path::Path::new(&dir).join(format!("{file}.jsonl"));
    // The captures hold user content: owner-only on Unix, whatever the umask.
    let mut mkdir = std::fs::DirBuilder::new();
    mkdir.recursive(true);
    let mut open = std::fs::OpenOptions::new();
    open.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        mkdir.mode(0o700);
        open.mode(0o600);
    }
    let res = mkdir
        .create(&dir)
        .and_then(|_| open.open(&path))
        .and_then(|mut f| {
            // `mode` only applies on create: tighten a file left by an older run.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
            std::io::Write::write_all(&mut f, line.as_bytes())
        });
    if let Err(e) = res {
        tracing::warn!(path = %path.display(), "request capture failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::THINKING_BINDING_BETA;

    /// A `response_format` structured outputs cannot serve is refused by the
    /// stream function itself, before its sink opens or anything is sent.
    #[tokio::test]
    async fn an_unsendable_response_format_is_refused_before_the_sink_opens() {
        for format in [
            json!({ "type": "json" }),
            json!({ "type": "json", "schema": { "type": "object" } }),
        ] {
            let iii = iii_sdk::register_worker("ws://127.0.0.1:0", iii_sdk::InitOptions::default());
            let stream = make_stream(
                iii,
                reqwest::Client::new(),
                ScaffoldCache::new(),
                StreamAborts::new(),
            );
            let input: ProviderStreamInput = serde_json::from_value(json!({
                "writer_ref": { "channel_id": "c", "access_key": "k", "direction": "write" },
                "model": "claude-haiku-4-5",
                "messages": [],
                "response_format": format,
            }))
            .unwrap();
            // Bounded: without the refusal the stream would go on to open its
            // sink against an engine that is not there.
            let answer = tokio::time::timeout(std::time::Duration::from_secs(5), stream(input))
                .await
                .expect("refused before the sink opens, not left waiting");
            match answer {
                Err(Error::Remote { code, .. }) => assert_eq!(code, "provider/invalid_request"),
                other => panic!("{format}: expected provider/invalid_request, got {other:?}"),
            }
        }
    }

    /// A forced call on a model that cannot take one is refused by the stream
    /// function itself, before its sink opens or anything is sent.
    #[tokio::test]
    async fn a_forced_call_on_a_refusing_model_is_refused_before_the_sink_opens() {
        let iii = iii_sdk::register_worker("ws://127.0.0.1:0", iii_sdk::InitOptions::default());
        let stream = make_stream(
            iii,
            reqwest::Client::new(),
            ScaffoldCache::new(),
            StreamAborts::new(),
        );
        for model in ["claude-sonnet-5-5", "claude-opus-5-6", "claude-sonnet-5-6"] {
            for choice in [json!("required"), json!({ "function_id": "todo::add" })] {
                let input: ProviderStreamInput = serde_json::from_value(json!({
                    "writer_ref": { "channel_id": "c", "access_key": "k", "direction": "write" },
                    "model": model,
                    "messages": [],
                    "tools": [{ "name": "todo::add", "description": "d", "parameters": { "type": "object" } }],
                    "tool_choice": choice,
                }))
                .unwrap();
                match stream(input).await {
                    Err(Error::Remote { code, .. }) => {
                        assert_eq!(code, "provider/invalid_request", "{model} {choice}");
                    }
                    other => panic!("{model} {choice}: expected a refusal, got {other:?}"),
                }
            }
        }
    }

    #[test]
    fn capture_appends_wrapper_lines_without_credentials() {
        let dir = std::env::temp_dir().join(format!("pa-capture-{}", uuid::Uuid::new_v4()));
        let dir_s = dir.to_string_lossy().into_owned();
        let headers = [
            ("x-api-key", "sk-secret".to_string()),
            ("anthropic-beta", THINKING_BINDING_BETA.to_string()),
        ];
        let body = json!({ "model": "m", "messages": [{ "role": "user", "content": "hi" }] });
        for _ in 0..2 {
            capture(Some(dir_s.clone()), Some("s/../x"), &headers, &body);
        }
        // no session: nothing written (the summarizer path)
        capture(Some(dir_s.clone()), None, &headers, &body);

        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["s_2f.._2fx.jsonl"]);
        let text = std::fs::read_to_string(dir.join("s_2f.._2fx.jsonl")).unwrap();
        assert!(!text.contains("sk-secret"), "{text}");
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        for line in &lines {
            assert_eq!(line["conversation_id"], "s/../x");
            assert_eq!(
                line["headers"],
                json!({ "anthropic-beta": THINKING_BINDING_BETA })
            );
            assert_eq!(line["request"], body);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn capture_gives_distinct_session_ids_distinct_files() {
        let dir = std::env::temp_dir().join(format!("pa-capture-{}", uuid::Uuid::new_v4()));
        let dir_s = dir.to_string_lossy().into_owned();
        for sid in ["s/a", "s_a", "..", "", "Ab", "ab"] {
            capture(Some(dir_s.clone()), Some(sid), &[], &json!({}));
        }
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        // "Ab" and "ab" stay apart on case-insensitive filesystems too.
        assert_eq!(
            names,
            [
                "...jsonl",
                ".jsonl",
                "_41b.jsonl",
                "ab.jsonl",
                "s_2fa.jsonl",
                "s_5fa.jsonl"
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn capture_keeps_dir_and_files_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let root = std::env::temp_dir().join(format!("pa-capture-{}", uuid::Uuid::new_v4()));
        let dir = root.join("nested");
        let dir_s = dir.to_string_lossy().into_owned();
        capture(Some(dir_s.clone()), Some("new"), &[], &json!({}));
        assert_eq!(mode(&root), 0o700);
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("new.jsonl")), 0o600);

        let old = dir.join("old.jsonl");
        std::fs::write(&old, "").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
        capture(Some(dir_s), Some("old"), &[], &json!({}));
        assert_eq!(mode(&old), 0o600);
        assert_eq!(std::fs::read_to_string(&old).unwrap().lines().count(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn capture_writes_nothing_for_an_empty_or_relative_dir() {
        // cargo runs tests from the crate dir, where the worker runs too.
        let sid = format!("pa-capture-{}", uuid::Uuid::new_v4());
        let relative = format!("{sid}-dir");
        for dir in ["", relative.as_str()] {
            capture(Some(dir.into()), Some(&sid), &[], &json!({}));
        }
        assert!(!std::path::Path::new(&format!("{sid}.jsonl")).exists());
        assert!(!std::path::Path::new(&relative).exists());
    }
}
