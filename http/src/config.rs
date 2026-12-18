use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

fn default_port() -> u16 {
    3111
}

fn default_port_up_to() -> u16 {
    3999
}

fn default_host() -> String {
    "0.0.0.0".to_string()
}

fn default_timeout() -> u64 {
    30000
}

fn default_concurrency_request_limit() -> usize {
    1024
}

/// HTTP server settings. Doc comments on each field flow into the JSON Schema
/// (via `schemars`) that the `iii-http` configuration entry registers, so an
/// agent introspecting the schema sees the same descriptions and defaults
/// documented here.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestApiConfig {
    /// TCP port the HTTP server binds to. Defaults to 3111. Use 0 to bind an
    /// OS-assigned ephemeral port (handy in tests).
    #[serde(default = "default_port")]
    pub port: u16,

    /// Highest port tried when `port` is already in use: the server binds the
    /// first free port in `port..=port_up_to`, in order. Defaults to 3999.
    /// Ignored for port 0 or when `port` is already at/above this bound.
    #[serde(default = "default_port_up_to")]
    pub port_up_to: u16,

    /// Host/interface to bind. Defaults to "0.0.0.0" (all interfaces).
    /// Supports `${VAR:default}` env expansion since it is a string field.
    #[serde(default = "default_host")]
    pub host: String,

    /// Optional restricted listener. Disabled when omitted/null; only routes
    /// explicitly registered with `public_webhook: true` are reachable here.
    #[serde(default)]
    pub webhook_listener: Option<WebhookListenerConfig>,

    /// Per-request timeout in milliseconds; on expiry the server returns
    /// 504 Gateway Timeout. Defaults to 30000 (30s).
    #[serde(default = "default_timeout")]
    pub default_timeout: u64,

    /// CORS policy. When omitted, a permissive layer (any origin/method) is
    /// used. Set this to restrict allowed origins and methods.
    #[serde(default)]
    pub cors: Option<CorsConfig>,

    /// Maximum number of in-flight requests; requests over the limit wait for
    /// a slot. Must be at least 1 — a zero-permit limit would hang every
    /// request, so the schema rejects 0 at `configuration::set` time and any
    /// 0 loaded from a file (bypassing the schema) is clamped to 1.
    /// Defaults to 1024.
    #[serde(default = "default_concurrency_request_limit")]
    #[schemars(range(min = 1))]
    pub concurrency_request_limit: usize,

    /// Whether a `500` body carries the failed handler's own error code and
    /// message. When off, the body is a generic `INTERNAL_ERROR` with an
    /// `error_id`, and the detail (which can hold paths, stack text or
    /// secrets) stays in the worker's log line with the same `error_id`.
    /// When omitted: on, unless the process runs on iii cloud
    /// (`III_CLOUD=1`). An explicit value always wins.
    #[serde(default)]
    pub expose_error_detail: Option<bool>,

    /// Global middleware run on every route before the handler, in ascending
    /// `priority` order. A route adds its own in its observer args
    /// (`middleware_function_ids`).
    #[serde(default)]
    pub middleware: Vec<MiddlewareConfig>,
}

/// Binding for the opt-in-only HTTP listener. Never inherits the normal host.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookListenerConfig {
    /// Loopback by default; expose only this listener through a reverse proxy.
    #[serde(default = "default_webhook_host")]
    pub host: String,
    /// Restricted port, separate from the normal listener (3111).
    #[serde(default = "default_webhook_port")]
    pub port: u16,
}

fn default_webhook_host() -> String {
    "127.0.0.1".to_string()
}

fn default_webhook_port() -> u16 {
    3112
}

impl Default for WebhookListenerConfig {
    fn default() -> Self {
        Self {
            host: default_webhook_host(),
            port: default_webhook_port(),
        }
    }
}

impl RestApiConfig {
    /// Normalize a freshly-loaded config. Runs on every load path (static
    /// block, seed, or a value read back from the configuration worker):
    /// - Sort global middleware by priority — views iterate in stored order.
    /// - Clamp `concurrency_request_limit` to ≥ 1. The schema's `minimum: 1`
    ///   only guards `configuration::set`; values loaded from a hand-edited
    ///   adapter file or static yaml bypass it, and a zero-permit
    ///   `ConcurrencyLimitLayer` would hang every request.
    pub fn normalized(mut self) -> Self {
        self.middleware.sort_by_key(|m| m.priority);
        if self.concurrency_request_limit == 0 {
            tracing::warn!(
                "iii-http: concurrency_request_limit 0 would block all requests; clamped to 1"
            );
            self.concurrency_request_limit = 1;
        }
        self
    }

    /// Whether a `500` body carries the handler's error text
    /// ([`Self::expose_error_detail`]).
    pub fn exposes_error_detail(&self) -> bool {
        self.exposes_error_detail_on(std::env::var("III_CLOUD").is_ok_and(|v| v == "1"))
    }

    fn exposes_error_detail_on(&self, cloud: bool) -> bool {
        self.expose_error_detail.unwrap_or(!cloud)
    }

    pub fn from_json(value: &serde_json::Value) -> Result<Self, String> {
        serde_json::from_value(value.clone())
            .map(Self::normalized)
            .map_err(|e| format!("json parse: {e}"))
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("RestApiConfig serializes")
    }

    pub fn validate(&self) -> Result<(), String> {
        Ok(()) // normalized already guarantees invariants
    }

    pub fn json_schema() -> serde_json::Value {
        let root = schemars::schema_for!(RestApiConfig);
        let mut schema = serde_json::to_value(&root.schema).expect("schema serializes");
        // Nested types (CorsConfig, MiddlewareConfig) are emitted as `$ref`s into
        // `#/definitions`; without carrying the definitions the schema has
        // dangling refs and `configuration::register` rejects it as invalid.
        if let Some(obj) = schema.as_object_mut()
            && !root.definitions.is_empty()
        {
            obj.insert(
                "definitions".into(),
                serde_json::to_value(&root.definitions).expect("definitions serialize"),
            );
        }
        schema
    }
}

impl Default for RestApiConfig {
    fn default() -> Self {
        Self {
            port: default_port(),
            port_up_to: default_port_up_to(),
            host: default_host(),
            webhook_listener: None,
            default_timeout: default_timeout(),
            cors: None,
            concurrency_request_limit: default_concurrency_request_limit(),
            expose_error_detail: None,
            middleware: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MiddlewareConfig {
    /// ID of the function to invoke as middleware (e.g. `middleware::auth`).
    pub function_id: String,
    /// Lifecycle phase. Currently only "preHandler" (runs before the handler)
    /// is supported. Defaults to "preHandler".
    #[serde(default = "default_phase")]
    pub phase: String,
    /// Execution order among global middleware; lower runs first. Defaults to 0.
    #[serde(default)]
    pub priority: i64,
}

fn default_phase() -> String {
    "preHandler".to_string()
}

#[derive(Debug, Clone, Deserialize, Serialize, Default, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CorsConfig {
    /// Allowed CORS origins (e.g. "https://app.example.com"). Use "*" to allow
    /// any origin. An EMPTY list also allows any origin (permissive fallback)
    /// — to restrict origins, list them explicitly.
    #[serde(default)]
    pub allowed_origins: Vec<String>,

    /// Allowed CORS methods (e.g. "GET", "POST"). An EMPTY list allows any
    /// method (permissive fallback) — to restrict methods, list them
    /// explicitly.
    #[serde(default)]
    pub allowed_methods: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // =========================================================================
    // RestApiConfig defaults
    // =========================================================================

    #[test]
    fn webhook_defaults_and_schema_are_backwards_compatible() {
        let old = RestApiConfig::from_json(&serde_json::json!({})).unwrap();
        assert!(old.webhook_listener.is_none());
        let enabled =
            RestApiConfig::from_json(&serde_json::json!({"webhook_listener": {}})).unwrap();
        assert_eq!(
            enabled.webhook_listener,
            Some(WebhookListenerConfig::default())
        );
        assert!(
            RestApiConfig::from_json(&serde_json::json!({"webhook_listener": {"port": 65536}}))
                .is_err()
        );
        assert!(
            RestApiConfig::from_json(&serde_json::json!({"webhook_listener": {"hots": "bad"}}))
                .is_err()
        );
        let schema = RestApiConfig::json_schema();
        assert_eq!(
            schema["properties"]["webhook_listener"]["default"],
            serde_json::Value::Null
        );
        assert_eq!(
            schema["definitions"]["WebhookListenerConfig"]["properties"]["host"]["default"],
            "127.0.0.1"
        );
        assert_eq!(
            schema["definitions"]["WebhookListenerConfig"]["properties"]["port"]["default"],
            3112
        );
    }

    #[test]
    fn rest_api_config_default_values() {
        let config = RestApiConfig::default();
        assert_eq!(config.port, 3111);
        assert_eq!(config.host, "0.0.0.0");
        assert_eq!(config.default_timeout, 30000);
        assert!(config.cors.is_none());
        assert_eq!(config.concurrency_request_limit, 1024);
    }

    #[test]
    fn rest_api_config_deserialize_empty_json() {
        let config: RestApiConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(config.port, 3111);
        assert_eq!(config.host, "0.0.0.0");
        assert_eq!(config.default_timeout, 30000);
        assert!(config.cors.is_none());
        assert_eq!(config.concurrency_request_limit, 1024);
    }

    #[test]
    fn rest_api_config_deserialize_custom_values() {
        let json = r#"{
            "port": 8080,
            "host": "127.0.0.1",
            "default_timeout": 5000,
            "concurrency_request_limit": 512
        }"#;
        let config: RestApiConfig = serde_json::from_str(json).unwrap();
        assert_eq!(config.port, 8080);
        assert_eq!(config.host, "127.0.0.1");
        assert_eq!(config.default_timeout, 5000);
        assert_eq!(config.concurrency_request_limit, 512);
        assert!(config.cors.is_none());
    }

    #[test]
    fn rest_api_config_deserialize_with_cors() {
        let json = r#"{
            "cors": {
                "allowed_origins": ["http://localhost:3000", "https://example.com"],
                "allowed_methods": ["GET", "POST"]
            }
        }"#;
        let config: RestApiConfig = serde_json::from_str(json).unwrap();
        let cors = config.cors.unwrap();
        assert_eq!(
            cors.allowed_origins,
            vec!["http://localhost:3000", "https://example.com"]
        );
        assert_eq!(cors.allowed_methods, vec!["GET", "POST"]);
    }

    #[test]
    fn rest_api_config_serialize_roundtrip() {
        let config = RestApiConfig {
            port: 9090,
            port_up_to: 3999,
            host: "localhost".to_string(),
            webhook_listener: None,
            default_timeout: 10000,
            cors: Some(CorsConfig {
                allowed_origins: vec!["*".to_string()],
                allowed_methods: vec!["GET".to_string()],
            }),
            concurrency_request_limit: 256,
            expose_error_detail: None,
            middleware: Vec::new(),
        };
        let json_str = serde_json::to_string(&config).unwrap();
        let deserialized: RestApiConfig = serde_json::from_str(&json_str).unwrap();
        assert_eq!(deserialized.port, 9090);
        assert_eq!(deserialized.host, "localhost");
        assert_eq!(deserialized.default_timeout, 10000);
        assert_eq!(deserialized.concurrency_request_limit, 256);
        let cors = deserialized.cors.unwrap();
        assert_eq!(cors.allowed_origins, vec!["*"]);
        assert_eq!(cors.allowed_methods, vec!["GET"]);
    }

    #[test]
    fn middleware_config_deny_unknown_fields() {
        // A typo'd key inside a middleware object (e.g. "priorty") must fail
        // loudly instead of silently running the middleware at priority 0 —
        // global middleware is the auth/rate-limit chain, so ordering typos
        // are security-relevant.
        let json = r#"{
            "middleware": [
                {"function_id": "fn::auth", "priorty": 5}
            ]
        }"#;
        let result: Result<RestApiConfig, _> = serde_json::from_str(json);
        assert!(
            result.is_err(),
            "should reject unknown fields in middleware entries"
        );
    }

    #[test]
    fn normalized_clamps_zero_concurrency_limit() {
        let config: RestApiConfig =
            serde_json::from_str(r#"{"concurrency_request_limit": 0}"#).unwrap();
        assert_eq!(config.normalized().concurrency_request_limit, 1);
    }

    #[test]
    fn rest_api_config_deny_unknown_fields() {
        let json = r#"{"port": 3111, "unknown_field": true}"#;
        let result: Result<RestApiConfig, _> = serde_json::from_str(json);
        assert!(result.is_err(), "should reject unknown fields");
    }

    // =========================================================================
    // CorsConfig
    // =========================================================================

    #[test]
    fn cors_config_default() {
        let cors = CorsConfig::default();
        assert!(cors.allowed_origins.is_empty());
        assert!(cors.allowed_methods.is_empty());
    }

    #[test]
    fn cors_config_deserialize_empty() {
        let cors: CorsConfig = serde_json::from_str("{}").unwrap();
        assert!(cors.allowed_origins.is_empty());
        assert!(cors.allowed_methods.is_empty());
    }

    #[test]
    fn cors_config_deserialize_partial() {
        let json = r#"{"allowed_origins": ["http://example.com"]}"#;
        let cors: CorsConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cors.allowed_origins, vec!["http://example.com"]);
        assert!(cors.allowed_methods.is_empty());
    }

    #[test]
    fn cors_config_deny_unknown_fields() {
        let json = r#"{"allowed_origins": [], "fake_key": true}"#;
        let result: Result<CorsConfig, _> = serde_json::from_str(json);
        assert!(
            result.is_err(),
            "should reject unknown fields in CorsConfig"
        );
    }

    #[test]
    fn rest_api_config_deny_unknown_nested_cors_field() {
        let json = r#"{
            "cors": {
                "allowed_origins": ["*"],
                "allow_credentials": true
            }
        }"#;
        let result: Result<RestApiConfig, _> = serde_json::from_str(json);
        assert!(
            result.is_err(),
            "should reject unknown fields in nested CorsConfig"
        );
    }

    // =========================================================================
    // YAML deserialization (via serde_yaml_ng)
    // =========================================================================

    #[test]
    fn rest_api_config_from_yaml() {
        let yaml = r#"
port: 4000
host: "192.168.1.1"
default_timeout: 60000
concurrency_request_limit: 2048
cors:
  allowed_origins:
    - "https://app.example.com"
  allowed_methods:
    - "GET"
    - "POST"
    - "PUT"
"#;
        let config: RestApiConfig = serde_yaml_ng::from_str(yaml).unwrap();
        assert_eq!(config.port, 4000);
        assert_eq!(config.host, "192.168.1.1");
        assert_eq!(config.default_timeout, 60000);
        assert_eq!(config.concurrency_request_limit, 2048);
        let cors = config.cors.unwrap();
        assert_eq!(cors.allowed_origins, vec!["https://app.example.com"]);
        assert_eq!(cors.allowed_methods, vec!["GET", "POST", "PUT"]);
    }

    #[test]
    fn rest_api_config_from_yaml_defaults() {
        let yaml = "{}";
        let config: RestApiConfig = serde_yaml_ng::from_str(yaml).unwrap();
        assert_eq!(config.port, 3111);
        assert_eq!(config.host, "0.0.0.0");
    }

    // =========================================================================
    // MiddlewareConfig
    // =========================================================================

    #[test]
    fn rest_api_config_with_middleware() {
        let json = r#"{
            "middleware": [
                {
                    "function_id": "fn::auth_middleware",
                    "phase": "preHandler",
                    "priority": 10
                },
                {
                    "function_id": "fn::logging_middleware",
                    "phase": "preHandler",
                    "priority": 5
                }
            ]
        }"#;
        let config: RestApiConfig = serde_json::from_str(json).unwrap();
        assert_eq!(config.middleware.len(), 2);
        assert_eq!(config.middleware[0].function_id, "fn::auth_middleware");
        assert_eq!(config.middleware[0].phase, "preHandler");
        assert_eq!(config.middleware[0].priority, 10);
        assert_eq!(config.middleware[1].function_id, "fn::logging_middleware");
        assert_eq!(config.middleware[1].phase, "preHandler");
        assert_eq!(config.middleware[1].priority, 5);
    }

    #[test]
    fn rest_api_config_without_middleware_defaults_empty() {
        let config: RestApiConfig = serde_json::from_str("{}").unwrap();
        assert!(
            config.middleware.is_empty(),
            "middleware should default to empty vec"
        );
    }

    #[test]
    fn rest_api_config_middleware_from_yaml() {
        let yaml = r#"
middleware:
  - function_id: "fn::rate_limiter"
    phase: "preHandler"
    priority: 1
  - function_id: "fn::jwt_validator"
    phase: "preHandler"
    priority: 2
"#;
        let config: RestApiConfig = serde_yaml_ng::from_str(yaml).unwrap();
        assert_eq!(config.middleware.len(), 2);
        assert_eq!(config.middleware[0].function_id, "fn::rate_limiter");
        assert_eq!(config.middleware[0].priority, 1);
        assert_eq!(config.middleware[1].function_id, "fn::jwt_validator");
        assert_eq!(config.middleware[1].priority, 2);
    }

    #[test]
    fn rest_api_config_middleware_pre_sorted() {
        let json = r#"{
            "middleware": [
                {"function_id": "fn::c", "priority": 30},
                {"function_id": "fn::a", "priority": 10},
                {"function_id": "fn::b", "priority": 20}
            ]
        }"#;
        let mut config: RestApiConfig = serde_json::from_str(json).unwrap();
        config.middleware.sort_by_key(|m| m.priority);
        assert_eq!(config.middleware[0].function_id, "fn::a");
        assert_eq!(config.middleware[1].function_id, "fn::b");
        assert_eq!(config.middleware[2].function_id, "fn::c");
    }

    #[test]
    fn middleware_config_defaults_phase_and_priority() {
        let json = r#"{"function_id": "fn::my_mw"}"#;
        let mw: MiddlewareConfig = serde_json::from_str(json).unwrap();
        assert_eq!(mw.function_id, "fn::my_mw");
        assert_eq!(mw.phase, "preHandler");
        assert_eq!(mw.priority, 0);
    }

    // =========================================================================
    // from_json / to_json / validate / json_schema
    // =========================================================================

    #[test]
    fn from_json_to_json_roundtrip() {
        let value = serde_json::json!({
            "port": 7000,
            "host": "127.0.0.1",
            "middleware": [
                {"function_id": "fn::b", "priority": 2},
                {"function_id": "fn::a", "priority": 1}
            ]
        });
        let config = RestApiConfig::from_json(&value).unwrap();
        assert_eq!(config.port, 7000);
        assert_eq!(config.host, "127.0.0.1");
        // from_json runs normalized(), so middleware is sorted by priority.
        assert_eq!(config.middleware[0].function_id, "fn::a");
        assert_eq!(config.middleware[1].function_id, "fn::b");

        let round_tripped = config.to_json();
        assert_eq!(round_tripped["port"], 7000);
        assert_eq!(round_tripped["host"], "127.0.0.1");
    }

    #[test]
    fn from_json_rejects_unknown_fields() {
        let value = serde_json::json!({"port": 3111, "unknown_field": true});
        assert!(RestApiConfig::from_json(&value).is_err());
    }

    #[test]
    fn validate_default_config_is_ok() {
        assert!(RestApiConfig::default().validate().is_ok());
    }

    #[test]
    fn json_schema_has_minimum_one_on_concurrency_request_limit() {
        let schema = RestApiConfig::json_schema();
        let prop = &schema["properties"]["concurrency_request_limit"];
        assert_eq!(prop["minimum"].as_f64(), Some(1.0));
    }

    #[test]
    fn json_schema_embeds_definitions_for_nested_refs() {
        // `cors` and `middleware` are emitted as `$ref`s into `#/definitions`;
        // without carrying the definitions, `configuration::register` rejects
        // the schema as invalid (dangling refs).
        let schema = RestApiConfig::json_schema();
        assert!(schema["definitions"]["CorsConfig"].is_object());
        assert!(schema["definitions"]["MiddlewareConfig"].is_object());
    }

    #[test]
    fn port_up_to_defaults_to_3999_and_is_in_the_schema() {
        let config = RestApiConfig::from_json(&serde_json::json!({})).unwrap();
        assert_eq!(config.port_up_to, 3999);
        let config = RestApiConfig::from_json(&serde_json::json!({"port_up_to": 3200})).unwrap();
        assert_eq!(config.port_up_to, 3200);
        let schema = serde_json::to_value(schemars::schema_for!(RestApiConfig)).unwrap();
        assert_eq!(schema["properties"]["port_up_to"]["default"], 3999);
    }

    #[test]
    fn error_detail_defaults_to_shown_except_on_iii_cloud_and_an_explicit_value_wins() {
        let with = |set: Option<bool>, cloud: bool| {
            RestApiConfig {
                expose_error_detail: set,
                ..Default::default()
            }
            .exposes_error_detail_on(cloud)
        };
        assert!(with(None, false));
        assert!(!with(None, true));
        assert!(with(Some(true), true));
        assert!(!with(Some(false), false));
    }
}
