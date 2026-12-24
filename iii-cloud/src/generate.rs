//! `iii-cloud::secret::generate` (worker.md §6): a secret nobody types. Random bytes go straight to
//! iii cloud; the answer is the name. The value is never logged, kept, emitted or returned, and the
//! run here doesn't get it either.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use rand::RngCore;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cloud::Req;
use crate::ctx::{Ctx, now};
use crate::error::{CloudError, Res};
use crate::local::Manifest;
use crate::place::{self, Place, owner};
use crate::types::{CloudOutcome, LocalOutcome, Method, SecretRequest, SecretState};

const BYTES: u32 = 32;

/// `iii-cloud::secret::generate` input. The person's own.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretGenerate {
    pub environment_id: String,
    pub name: String,
    /// Random bytes, 16 to 128; the value is their hexadecimal digits. 32 when left out.
    #[serde(default)]
    #[schemars(range(min = 16, max = 128))]
    pub bytes: Option<u32>,
    /// Write over the value the name has now, its compose file's default too. Without it a name that has one is refused.
    #[serde(default)]
    pub replace: Option<bool>,
}

/// The secret is set in iii cloud. Its value is in iii cloud only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SecretGenerated {
    pub name: String,
    /// What couldn't be told before it was set, in plain words: whether iii cloud sets it itself, or whether a random
    /// value works for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<String>,
}

/// What iii cloud has for a name.
#[derive(Clone, PartialEq)]
struct Kept {
    builtin: bool,
    /// It has a value, also its compose file's default: what reads it reads that now.
    set: bool,
    /// Somebody gave it a value: a name with only its compose file's default was given none.
    given: bool,
    updated_at: Option<String>,
}

async fn kept(ctx: &Ctx, place: &Place, name: &str) -> Res<Option<Kept>> {
    let body = ctx
        .call(&Req::get(place.route("/variables")))
        .await
        .map_err(owner)?;
    let rows = body.get("variables").and_then(Value::as_array);
    let rows = rows.ok_or_else(|| {
        CloudError::new(
            "CLOUD_UNREADABLE",
            "iii cloud's variables can't be read now, so nothing was changed. Try again.",
        )
    })?;
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let row = rows
        .iter()
        .find(|v| text(v, "name").as_deref() == Some(name));
    Ok(row.map(|v| {
        let updated_at = text(v, "updated_at");
        let set = text(v, "status").as_deref() == Some("set");
        Kept {
            builtin: text(v, "type").as_deref() == Some("builtin"),
            set,
            given: set && updated_at.is_some(),
            updated_at,
        }
    }))
}

/// What a project signs or locks with by itself.
const ITS_OWN: [&str; 7] = [
    "SIGNING",
    "SESSION",
    "ENCRYPTION",
    "JWT",
    "COOKIE",
    "HMAC",
    "SALT",
];
/// What may be somebody else's to give, one half of a pair, or an address.
const MAY_BE_GIVEN: [&str; 10] = [
    "API", "APIKEY", "TOKEN", "WEBHOOK", "CLIENT", "DSN", "URL", "URI", "PUBLIC", "PRIVATE",
];
/// They give their keys themselves, whatever a project calls them.
const SERVICES: [(&str, &str); 63] = [
    ("ADYEN", "Adyen"),
    ("ALGOLIA", "Algolia"),
    ("ANTHROPIC", "Anthropic"),
    ("APPLE", "Apple"),
    ("AUTH0", "Auth0"),
    ("AWS", "AWS"),
    ("AZURE", "Azure"),
    ("BRAINTREE", "Braintree"),
    ("CLERK", "Clerk"),
    ("CLOUDFLARE", "Cloudflare"),
    ("DATADOG", "Datadog"),
    ("DISCORD", "Discord"),
    ("DROPBOX", "Dropbox"),
    ("FACEBOOK", "Facebook"),
    ("FIREBASE", "Firebase"),
    ("GCP", "Google Cloud"),
    ("GITHUB", "GitHub"),
    ("GITLAB", "GitLab"),
    ("GOOGLE", "Google"),
    ("HUBSPOT", "HubSpot"),
    ("INNGEST", "Inngest"),
    ("INTERCOM", "Intercom"),
    ("KNOCK", "Knock"),
    ("LINEAR", "Linear"),
    ("LINKEDIN", "LinkedIn"),
    ("MAILCHIMP", "Mailchimp"),
    ("MAILGUN", "Mailgun"),
    ("MAPBOX", "Mapbox"),
    ("META", "Meta"),
    ("MICROSOFT", "Microsoft"),
    ("MIXPANEL", "Mixpanel"),
    ("MONGODB", "MongoDB"),
    ("NEON", "Neon"),
    ("NETLIFY", "Netlify"),
    ("NOTION", "Notion"),
    ("OKTA", "Okta"),
    ("OPENAI", "OpenAI"),
    ("PADDLE", "Paddle"),
    ("PAYPAL", "PayPal"),
    ("PLAID", "Plaid"),
    ("POSTHOG", "PostHog"),
    ("POSTMARK", "Postmark"),
    ("PUSHER", "Pusher"),
    ("RESEND", "Resend"),
    ("SEGMENT", "Segment"),
    ("SENDGRID", "SendGrid"),
    ("SENTRY", "Sentry"),
    ("SHOPIFY", "Shopify"),
    ("SLACK", "Slack"),
    ("SQUARE", "Square"),
    ("STRIPE", "Stripe"),
    ("SUPABASE", "Supabase"),
    ("SVIX", "Svix"),
    ("TELEGRAM", "Telegram"),
    ("TWILIO", "Twilio"),
    ("TWITCH", "Twitch"),
    ("TWITTER", "Twitter"),
    ("UPSTASH", "Upstash"),
    ("VERCEL", "Vercel"),
    ("WHATSAPP", "WhatsApp"),
    ("WORKOS", "WorkOS"),
    ("ZENDESK", "Zendesk"),
    ("ZOOM", "Zoom"),
];
/// What is a value by itself, and not a length of time or a name.
const WORTH: [&str; 6] = ["KEY", "SECRET", "SALT", "HMAC", "JWT", "PASSWORD"];

/// Whether a random text can be the value of a name. `anyTextWorks` of the native screens (`native-ui/src/model/values.ts`)
/// offers it for `Works` alone: `tests/fixtures/random-names.json` keeps the two the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Random {
    Works,
    /// Nobody can tell by the name.
    Doubt,
    /// Somebody else gives the value: the service of this name, or one the name doesn't say.
    Given(Option<&'static str>),
}

/// Told by the name alone.
pub fn random_for(name: &str) -> Random {
    let name = name.to_ascii_uppercase();
    let words: Vec<&str> = name.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    let some = |of: &[&str]| words.iter().any(|w| of.contains(w));
    let pair = |a: &str, b: &str| words.windows(2).any(|w| w == [a, b]);
    if let Some((_, service)) = SERVICES.iter().find(|(word, _)| words.contains(word)) {
        return Random::Given(Some(service));
    }
    // `ACCESS_TOKEN_SECRET` signs a project's own tokens, and `API_KEY_SALT` hides the keys it gives.
    let key = pair("API", "KEY") || some(&["APIKEY"]) || name.ends_with("ACCESS_TOKEN");
    let client = pair("CLIENT", "ID") || pair("CLIENT", "SECRET");
    if client || some(&["WEBHOOK", "DSN"]) || key && !some(&ITS_OWN) {
        return Random::Given(None);
    }
    let worth = words.last().is_some_and(|w| WORTH.contains(w));
    match some(&ITS_OWN) && !some(&MAY_BE_GIVEN) && worth {
        true => Random::Works,
        false => Random::Doubt,
    }
}

/// Set `name` to random bytes in the environment.
pub async fn generate(ctx: &Arc<Ctx>, request: SecretGenerate) -> Res<SecretGenerated> {
    let name = request.name.as_str();
    if let Some(why) = crate::secret::name_refusal(name) {
        return Err(CloudError::new("NAME_NOT_ALLOWED", why));
    }
    let bytes = request.bytes.unwrap_or(BYTES);
    if !(16..=128).contains(&bytes) {
        return Err(CloudError::invalid("bytes goes from 16 to 128"));
    }
    if crate::local::database_shaped(name) {
        return Err(CloudError::new(
            "DATABASE_FROM_CLOUD",
            format!("{name} is a database's address: a random value would not reach one."),
        ));
    }
    let random = random_for(name);
    if let Random::Given(by) = random {
        let from = match by {
            Some(service) => format!("comes from {service}: copy it from your account there"),
            None => "comes from the service it is for: copy it from there".into(),
        };
        return Err(CloudError::new(
            "GIVEN_ELSEWHERE",
            format!("{name} {from}. A random value would be saved, and fail when it is used."),
        ));
    }
    let place = place::find(ctx, &request.environment_id).await?;
    let environment = place::environment(ctx, &place).await?;
    let by_cloud = || {
        CloudError::new(
            "BOUND_BY_CLOUD",
            format!("iii cloud sets {name} itself at each deploy."),
        )
    };
    let manifest = environment.get("manifest").and_then(Value::as_str);
    let compose_folder = place::home_of(ctx, &place, &environment);
    let compose = (compose_folder.as_deref()).and_then(|folder| Manifest::load(folder, manifest));
    if compose.as_ref().is_some_and(|m| m.binds(name)) {
        return Err(by_cloud());
    }
    // Of two writers at once for a name, a person's too, the second finds what the first wrote.
    let _one = crate::secret::name_lock(&place.environment, name)
        .lock_owned()
        .await;
    let before = kept(ctx, &place, name).await?;
    if before.as_ref().is_some_and(|k| k.builtin) {
        return Err(by_cloud());
    }
    // Only the compose file tells whether iii cloud sets this one.
    let bound = (compose.is_none() && crate::local::may_be_bound(name)).then(|| {
        format!(
            "The project's compose file can't be read on this machine, so it isn't known whether iii cloud sets {name} itself. If it does, the deploy sets it over this value."
        )
    });
    let doubt = (random == Random::Doubt).then(|| {
        format!(
            "Its name doesn't tell whether a random value works for {name}. If another service gives it, set that value instead."
        )
    });
    let unchecked: Vec<String> = bound.into_iter().chain(doubt).collect();
    let unchecked = (!unchecked.is_empty()).then(|| unchecked.join(" "));
    if before.as_ref().is_some_and(|k| k.set) && request.replace != Some(true) {
        return Err(CloudError::new(
            "ALREADY_SET",
            format!("{name} already has a value."),
        ));
    }
    let value = {
        let mut random = vec![0u8; bytes as usize];
        rand::thread_rng().fill_bytes(&mut random);
        hex::encode(random)
    };
    // Known to redaction before the write starts: a call that is cancelled may still have written it.
    ctx.known_secrets.lock().unwrap().push(value.clone());
    let mut put = Req::post(
        place.route(&format!("/variables/{name}")),
        json!({ "type": "secret", "value": value }),
    );
    put.verb = Some(reqwest::Method::PUT);
    if let Err(e) = ctx.call(&put).await {
        if !crate::secret::write_may_have_landed(&e) {
            return Err(refused(ctx, e).await);
        }
        crate::secret::mark_values_saved(ctx, &place.environment);
        // No answer: what iii cloud has now tells only that nothing was written. A name that changed may have
        // somebody else's value, so nobody who waits for it is answered.
        let (code, why) = match kept(ctx, &place, name).await {
            Ok(now) if now == before => (
                "NOT_SAVED",
                format!("iii cloud didn't answer, and {name} is as it was. Try again."),
            ),
            Ok(_) => (
                "MAY_BE_SET",
                format!(
                    "iii cloud didn't answer. {name} changed meanwhile, by this or by somebody else. Look at it before you try again."
                ),
            ),
            Err(_) => (
                "MAY_BE_SET",
                format!(
                    "iii cloud didn't answer, so {name} may have a new value or not. Look at it before you try again."
                ),
            ),
        };
        return Err(CloudError::new(code, why));
    }
    crate::secret::mark_values_saved(ctx, &place.environment);
    let folder = compose_folder.as_deref();
    let run = place::run_here(ctx, &place.environment, manifest, folder).await;
    settle(ctx, &place, name, run.as_deref(), manifest).await;
    Ok(SecretGenerated {
        name: name.to_string(),
        unchecked,
    })
}

/// iii cloud said no: nothing was written.
async fn refused(ctx: &Ctx, e: CloudError) -> CloudError {
    let e = owner(e);
    if e.code == place::ASK_AN_OWNER {
        return e;
    }
    let by_key = ctx.conn().await.method == Some(Method::ApiKey);
    if e.code == "NEEDS_BROWSER_SIGN_IN" || e.status == Some(403) && by_key {
        return CloudError::new(
            "NEEDS_BROWSER_SIGN_IN",
            "This API key can't write values. Sign in to iii cloud in the browser, then try again.",
        );
    }
    let code = match e.status {
        Some(403) => "ROLE_REQUIRED",
        Some(_) => "NOT_SAVED",
        None => return e,
    };
    let mut told = CloudError::new(code, crate::values::refusal_text(ctx, &e));
    told.status = e.status;
    told
}

/// Whether what runs in `run` reads the name from its `.env`, which doesn't have it.
fn lacks(run: &Path, manifest: Option<&str>, name: &str) -> bool {
    Manifest::load(run, manifest).is_some_and(|m| {
        crate::local::required_variables(&m)
            .iter()
            .any(|n| n == name)
            && !m.only_in_vault(name)
            && !crate::local::worktree_env(run, &m)
                .iter()
                .any(|(n, v)| n == name && !v.is_empty())
    })
}

/// The name has its value in iii cloud: whoever waited for it is answered, and it is no longer one an agent filled.
/// The run here never gets it, so a request it still needs a value from stays open for that part: the run it was
/// asked for in, else the one that is here.
async fn settle(
    ctx: &Arc<Ctx>,
    place: &Place,
    name: &str,
    run: Option<&Path>,
    manifest: Option<&str>,
) {
    let waits = |r: &SecretRequest| {
        r.environment_id == place.environment
            && r.name == name
            && matches!(r.state, SecretState::Waiting | SecretState::Failed)
    };
    let asked = ctx.store.read(|s| {
        let open = s.secrets.iter().filter(|r| waits(r)).cloned();
        open.collect::<Vec<_>>()
    });
    // Whether what runs where each was asked still lacks it. One that is asked while this looks isn't among them: it
    // waits on.
    let mut looked = HashMap::new();
    for r in asked {
        let own = r.target.map(|t| t.workspace).filter(|w| w.is_dir());
        let own = match own {
            Some(own) if place::runs_another(ctx, &place.environment, manifest, &own).await => None,
            own => own,
        };
        let run = own.as_deref().or(run);
        looked.insert(r.id, run.is_some_and(|run| lacks(run, manifest, name)));
    }
    let answered = ctx.store.update(|s| {
        if let Some(marks) = s.auto_filled.get_mut(&place.environment) {
            marks.remove(name);
        }
        let open = s.secrets.iter_mut().filter(|r| waits(r));
        let open = open.filter_map(|r| looked.get(&r.id).map(|lacks| (r, *lacks)));
        open.map(|(r, lacks)| {
            r.cloud = Some(CloudOutcome::Set);
            r.local_skipped = None;
            r.error = None;
            if lacks {
                r.state = SecretState::Waiting;
                r.local = None;
            } else {
                r.state = SecretState::Set;
                r.local = Some(LocalOutcome::Skipped);
                r.resolved_at = Some(now());
            }
            r.clone()
        })
        .collect::<Vec<_>>()
    });
    for r in &answered {
        crate::secret::emit(ctx, r);
    }
    if let Ok(sel) = crate::check::selected(ctx)
        && sel.env.id == place.environment
    {
        crate::status::refresh_variables(ctx, &sel).await;
    }
}
