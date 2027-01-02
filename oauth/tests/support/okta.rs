//! Only the Okta suite mounts these routes.
use crate::support::{APP_SECRET, Browser, Form, StandIn, World, answer, form, part, tokens};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use oauth::sign_in::SignInState;
use oauth::store::secret_name;
use oauth::tokens::unix_now;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path};
use wiremock::{Mock, Request, ResponseTemplate};

pub(super) const HERE: &str = "http://127.0.0.1:3111";
const KEY: &str = "MCowBQYDK2VwAyEAmade-up-public-key";
pub(super) const BASIC: &str = "client_secret_basic";
pub(super) const POST: &str = "client_secret_post";
pub(super) const PUBLIC: &str = "none";
pub(super) const ORG: &str = "";
pub(super) const CUSTOM: &str = "/oauth2/default";

pub(super) struct Okta {
    pub(super) world: World,
    issuer: String,
    api: String,
    pub(super) auth: &'static str,
    scopes: Vec<&'static str>,
}

impl Okta {
    pub(super) async fn new(server: &str, auth: &'static str) -> Self {
        let world = World::with(StandIn::empty().await).await;
        let domain = world.provider.uri();
        let issuer = format!("{domain}{server}");
        let api = format!("{}/v1", if server == ORG { "/oauth2" } else { server });
        let mut scopes = vec!["openid", "offline_access", "groups"];
        if server == CUSTOM {
            scopes.push("reports.read");
        }
        // https://developer.okta.com/docs/api/openapi/okta-oauth/oauth/orgas/getwellknownopenidconfiguration
        // https://developer.okta.com/docs/api/openapi/okta-oauth/oauth/customas/getwellknownopenidconfigurationcustomas
        // https://developer.okta.com/docs/api/openapi/okta-oauth/guides/client-auth
        // Both secret methods are advertised. Only the registered one works for this app.
        let description = json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{domain}{api}/authorize"),
            "token_endpoint": format!("{domain}{api}/token"),
            "revocation_endpoint": format!("{domain}{api}/revoke"),
            "jwks_uri": format!("{domain}{api}/keys"),
            "id_token_signing_alg_values_supported": ["RS256"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": [BASIC, POST, PUBLIC],
        });
        Mock::given(method("GET"))
            .and(path(format!("{server}/.well-known/openid-configuration")))
            .respond_with(answer(200, description))
            .mount(&world.provider.server)
            .await;
        let okta = Self {
            world,
            issuer,
            api,
            auth,
            scopes,
        };
        okta.configure();
        okta
    }

    pub(super) fn configure(&self) {
        let mut app = json!({
            "issuer": self.issuer, "client_id": "app", "token_endpoint_auth_method": self.auth
        });
        if self.auth != PUBLIC {
            app["client_secret"] = json!("secret://APP");
        }
        self.world.live.apply(&json!({
            "providers": {"okta": app},
            "tokens": {"mail": {"provider": "okta", "readers": ["email"], "scopes": self.scopes}}
        }));
        assert_eq!(self.world.live.problem(), None);
    }

    // https://developer.okta.com/docs/api/openapi/okta-oauth/guides/client-auth
    pub(super) async fn expect(
        &self,
        endpoint: &str,
        fields: &[(&str, &str)],
        reply: ResponseTemplate,
    ) {
        let mut expected: Form = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let mut header = None;
        if self.auth == BASIC {
            header = Some(format!(
                "Basic {}",
                STANDARD.encode(format!("app:{APP_SECRET}"))
            ));
        } else {
            expected.insert("client_id".into(), "app".into());
            if self.auth == POST {
                expected.insert("client_secret".into(), APP_SECRET.into());
            }
        }
        Mock::given(method("POST"))
            .and(path(format!("{}/{endpoint}", self.api)))
            .and(move |request: &Request| {
                let mut body = form(request);
                if body.contains_key("code_challenge") {
                    return false;
                }
                if let Some(verifier) = body.remove("code_verifier") {
                    body.insert(
                        "code_challenge".into(),
                        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
                    );
                }
                body == expected
                    && request.headers.get("authorization").map(|v| v.as_bytes())
                        == header.as_deref().map(str::as_bytes)
            })
            .respond_with(reply)
            .up_to_n_times(1)
            .expect(1)
            .mount(&self.world.provider.server)
            .await;
    }

    // https://developer.okta.com/docs/api/openapi/okta-oauth/oauth/orgas/token
    // https://developer.okta.com/docs/guides/customize-tokens-groups-claim/main/
    // https://openid.net/specs/openid-connect-core-1_0.html#RefreshTokenResponse
    // The signature is a placeholder. The reader verifies it.
    pub(super) fn grant(
        &self,
        access: &str,
        refresh: Option<&str>,
        nonce: Option<&str>,
        groups: bool,
    ) -> ResponseTemplate {
        let mut body = tokens(access, refresh, 3600);
        body["scope"] = json!(self.scopes.join(" "));
        let now = unix_now();
        let mut claims = json!({
            "iss": self.issuer, "aud": "app", "sub": "00uExample",
            "iat": now, "exp": now + 3600, "jti": format!("id-{access}")
        });
        if let Some(nonce) = nonce {
            claims["nonce"] = json!(nonce);
        }
        if groups {
            claims["groups"] = json!(["staff"]);
        }
        let encode = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let header = encode(json!({"alg":"RS256", "kid":"test-key"}));
        body["id_token"] = json!(format!("{header}.{}.c2ln", encode(claims)));
        answer(200, body)
    }

    pub(super) async fn sign_in(&self, groups: bool) -> String {
        let worker = &self.world.worker;
        let begun = worker
            .start_bound("email", "mail", KEY, HERE)
            .await
            .unwrap();
        let mut browser = Browser::default();
        let url = browser.open(worker, &begun.url).unwrap();
        assert_eq!(url.path(), format!("{}/authorize", self.api));
        assert_eq!(part(&url, "client_id"), "app");
        assert_eq!(part(&url, "response_type"), "code");
        assert_eq!(part(&url, "scope"), self.scopes.join(" "));
        assert_eq!(part(&url, "code_challenge_method"), "S256");
        let redirect = format!("{HERE}/oauth/callback/okta");
        assert_eq!(part(&url, "redirect_uri"), redirect);
        let nonce = part(&url, "nonce");
        assert_eq!(nonce, "ksAUg3mkaaQUi4j6_oiUpGf4mNt8HdKH12WlUXUN5os");
        // https://developer.okta.com/docs/guides/implement-grant-type/authcodepkce/main/
        self.expect(
            "token",
            &[
                ("grant_type", "authorization_code"),
                ("code", "one"),
                ("redirect_uri", &redirect),
                ("code_challenge", &part(&url, "code_challenge")),
            ],
            self.grant("a1", Some("r1"), Some(&nonce), groups),
        )
        .await;
        browser
            .come_back_to(
                worker,
                "okta",
                &[("state", &part(&url, "state")), ("code", "one")],
            )
            .await;
        assert_eq!(worker.standing(&begun.id).unwrap().state, SignInState::Done);
        assert_eq!(self.world.mail().await.as_deref(), Ok("a1"));
        let id = worker.id_token_for("email", "mail").await.unwrap();
        assert_eq!(id.first.as_ref(), Some(&id.newest.token));
        let claims = id.newest.claims::<Value>().unwrap();
        assert_eq!(claims["nonce"], nonce);
        assert_eq!(
            claims.get("groups").cloned(),
            groups.then(|| json!(["staff"]))
        );
        nonce
    }

    pub(super) fn expire(&self) {
        let mut saved = self.world.stored().unwrap();
        saved["held"]["expires_at"] = json!(unix_now() - 1);
        saved["held"]["id_token"]["expires_at"] = json!(unix_now() - 1);
        self.world
            .vault
            .put(&secret_name("mail"), &saved.to_string());
    }

    pub(super) async fn refresh(&self, old: &str, reply: ResponseTemplate) {
        self.expect(
            "token",
            &[("grant_type", "refresh_token"), ("refresh_token", old)],
            reply,
        )
        .await;
    }
}
