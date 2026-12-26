//! What an agent sends to iii cloud beside a deployment of its own work: back to a version that served, a failed
//! deployment again, one on its way stopped, a restart, a variable. Each is one write, under a permit of `power`.

use std::sync::Arc;

use reqwest::Method as Verb;
use serde_json::{Value, json};

use crate::check::Selected;
use crate::cloud::{Req, cloud_error};
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::power::{self, Act, Action, Caller, For, Permit, Standing};
use crate::types::*;

/// A deployment of the hand-off's environment, as iii cloud has it now.
struct Target {
    handoff: Handoff,
    sel: Selected,
    body: Value,
}

impl Target {
    fn text(&self, key: &str) -> &str {
        self.body.get(key).and_then(Value::as_str).unwrap_or("")
    }
    fn number(&self) -> u64 {
        number(&self.body)
    }
    fn commit(&self) -> &str {
        self.body
            .pointer("/commit/sha")
            .and_then(Value::as_str)
            .unwrap_or("")
    }
}

fn number(d: &Value) -> u64 {
    d.get("number").and_then(Value::as_u64).unwrap_or(0)
}

fn base(sel: &Selected) -> String {
    format!("/teams/{}/environments/{}", sel.team_id, sel.env.id)
}

async fn deployment(ctx: &Ctx, sel: &Selected, id: &str) -> Res<Value> {
    // It goes into the request's path.
    if !crate::place::plain(id) {
        return Err(CloudError::invalid(
            "deployment_id is not a deployment's id",
        ));
    }
    let body = ctx
        .call(&Req::get(format!("{}/deployments/{id}", base(sel))))
        .await
        .map_err(|e| match e.status {
            Some(404) => {
                CloudError::invalid(format!("{} has no deployment with that id", sel.env.name))
            }
            _ => crate::home::unreadable("the deployment"),
        })?;
    let own = |k: &str, v: &str| body.get(k).and_then(Value::as_str).is_none_or(|x| x == v);
    if !own("id", id) || !own("environment_id", &sel.env.id) {
        return Err(crate::home::unreadable("the deployment"));
    }
    Ok(body)
}

/// The deployment a call names. The hand-off's right to act comes first: one without it learns nothing here.
async fn target(ctx: &Arc<Ctx>, r: &AutoDeploymentRequest) -> Res<Target> {
    let Standing { handoff, sel } =
        power::stands(ctx, &r.handoff_id, &Caller::asking(ctx).await, For::Act).await?;
    let body = deployment(ctx, &sel, &r.deployment_id).await?;
    Ok(Target { handoff, sel, body })
}

fn action(act: Act, r: &AutoDeploymentRequest, commit: Option<String>) -> Action {
    Action {
        act,
        target: r.deployment_id.clone(),
        why: Some(r.why.clone()),
        expected_serving: r.expected_serving.clone(),
        commit,
        value: None,
    }
}

/// The write of a permit. An answer that says no changed nothing; a lost one leaves the act open.
async fn write(ctx: &Ctx, permit: &Permit, mut req: Req) -> Res<Value> {
    req.idempotency_key = Some(permit.key());
    permit.writing().await?;
    match ctx.raw(&req).await {
        Ok((200..=299, body)) => Ok(body),
        Ok((status, body)) => {
            // A timeout (408) is no answer.
            if (400..500).contains(&status) && status != 408 {
                permit.refused();
            }
            Err(cloud_error(status, &body))
        }
        Err(e) => {
            if e.status == Some(401) || matches!(e.code.as_str(), "NOT_CONNECTED" | "KEY_REJECTED")
            {
                permit.refused();
            }
            Err(e)
        }
    }
}

/// A write that makes a deployment, recorded as this agent's and followed.
async fn deploying(ctx: &Arc<Ctx>, permit: Permit, what: &str) -> Res<Deploy> {
    let id = permit.target().to_string();
    let req = Req::post(
        format!("{}/deployments/{id}/{what}", base(&permit.sel)),
        json!({}),
    );
    let out = match write(ctx, &permit, req).await {
        Ok(body) => {
            permit.landed("iii cloud took it.");
            crate::watch::made(ctx, &permit, &body).await
        }
        Err(e) => Err(e),
    };
    permit.ended(out.as_ref().map(Some));
    Ok(crate::agent_log::deploy(ctx, out?).await)
}

/// The number of the deployment whose code this one runs: a rollback runs an older one's.
async fn runs(ctx: &Ctx, sel: &Selected, d: &Value) -> Res<u64> {
    let mut d = d.clone();
    for _ in 0..8 {
        match d.get("rollback_of").and_then(Value::as_str) {
            Some(of) => d = deployment(ctx, sel, of).await?,
            None => return Ok(number(&d)),
        }
    }
    Err(crate::home::unreadable("which version it went back to"))
}

/// It went live once. One that a newer deployment took the place of before it ran did not.
fn served(d: &Value) -> bool {
    match crate::deploy::status_of(d) {
        "ready" => true,
        "replaced" => d
            .get("stages")
            .and_then(Value::as_array)
            .is_some_and(|all| {
                !all.is_empty()
                    && all.iter().all(|s| {
                        matches!(
                            s.get("status").and_then(Value::as_str),
                            Some("passed" | "skipped")
                        )
                    })
            }),
        _ => false,
    }
}

/// `iii-cloud::auto::rollback`: back to a version that served. Only back: to an older one than what serves, so it ends.
pub async fn rollback(ctx: &Arc<Ctx>, request: AutoDeploymentRequest) -> Res<Deploy> {
    let t = target(ctx, &request).await?;
    let (n, name) = (t.number(), &t.sel.env.name);
    let no = |why: String| Err(CloudError::new("NOT_A_ROLLBACK_TARGET", why));
    if !served(&t.body) {
        return no(format!(
            "#{n} never went live on {name} (it is {}), so there is no going back to it.",
            t.text("status").replace('_', " ")
        ));
    }
    if let Some(now) = power::serving(ctx, &t.sel).await?.raw {
        if now.get("id") == t.body.get("id") {
            return Err(CloudError::new(
                "ALREADY_LIVE",
                format!("#{n} is what {name} serves."),
            ));
        }
        if runs(ctx, &t.sel, &t.body).await? >= runs(ctx, &t.sel, &now).await? {
            return no(format!(
                "#{n} is not older than what {name} serves (#{}). Going back only goes to an older version; the person can take a step back undone.",
                number(&now)
            ));
        }
    }
    let permit = power::may(ctx, &t.handoff.id, action(Act::Rollback, &request, None)).await?;
    deploying(ctx, permit, "rollback").await
}

/// `iii-cloud::auto::retry`: a failed deployment again. In production, only of the commit its own check found ready.
pub async fn retry(ctx: &Arc<Ctx>, request: AutoDeploymentRequest) -> Res<Deploy> {
    let t = target(ctx, &request).await?;
    let (n, name) = (t.number(), &t.sel.env.name);
    if !matches!(t.text("status"), "failed" | "canceled") {
        return Err(CloudError::new(
            "NOT_RETRYABLE",
            format!(
                "#{n} did not fail on {name} (it is {}), so there is nothing to try again.",
                t.text("status").replace('_', " ")
            ),
        ));
    }
    // iii cloud keeps the code of an upload: its commit says where it is from, not what it is.
    let uploaded = t.body.pointer("/source/kind").and_then(Value::as_str) == Some("upload");
    if uploaded && t.sel.env.production {
        return Err(power::ask_the_person(format!(
            "The code of #{n} was uploaded, so nobody can say it is the commit your check found ready."
        )));
    }
    let commit = ctx
        .store
        .read(|s| power::ready(s, &t.handoff))
        .map(|(_, commit)| commit)
        .filter(|c| {
            crate::deploy::same_commit(c, t.commit())
                // Production took it by a pull request, so its deployment is of the merge.
                || power::merged_from(&t.handoff, c, t.commit())
        });
    let permit = power::may(ctx, &t.handoff.id, action(Act::Retry, &request, commit)).await?;
    deploying(ctx, permit, "retry").await
}

/// `iii-cloud::auto::cancel`: a deployment on its way stops. What serves stays.
pub async fn cancel(ctx: &Arc<Ctx>, request: AutoDeploymentRequest) -> Res<AutoActed> {
    let t = target(ctx, &request).await?;
    let (n, name) = (t.number(), &t.sel.env.name);
    if !matches!(t.text("status"), "queued" | "in_progress" | "needs_action") {
        return Err(CloudError::new(
            "NOT_RUNNING",
            format!(
                "#{n} is not on its way to {name} (it is {}), so there is nothing to cancel.",
                t.text("status").replace('_', " ")
            ),
        ));
    }
    let permit = power::may(ctx, &t.handoff.id, action(Act::Cancel, &request, None)).await?;
    let req = Req::post(
        format!(
            "{}/deployments/{}/cancel",
            base(&permit.sel),
            permit.target()
        ),
        json!({}),
    );
    let out = write(ctx, &permit, req).await;
    finished(permit, out.map(|_| format!("#{n} was stopped.")))
}

fn finished(permit: Permit, out: Res<String>) -> Res<AutoActed> {
    let environment = permit.sel.env.name.clone();
    match out {
        Ok(note) => {
            permit.note(&note);
            let act = permit.ended(Ok(None)).ok_or_else(|| {
                CloudError::new(
                    "HANDOFF_ENDED",
                    "It was done, and the hand-off is not here any more.",
                )
            })?;
            Ok(AutoActed { environment, act })
        }
        Err(e) => {
            permit.ended(Err(&e));
            Err(e)
        }
    }
}

/// `iii-cloud::auto::restart`: a group, or the engine.
pub async fn restart(ctx: &Arc<Ctx>, request: AutoRestartRequest) -> Res<AutoActed> {
    let engine = request.engine == Some(true);
    if engine == request.group.is_some() {
        return Err(CloudError::invalid(
            "say what restarts: `group`, or `engine: true`",
        ));
    }
    let Standing { handoff, sel } = power::stands(
        ctx,
        &request.handoff_id,
        &Caller::asking(ctx).await,
        For::Act,
    )
    .await?;
    let (target, path) = match &request.group {
        None => ("engine".to_string(), "/machines/engine/restart".to_string()),
        Some(group) => {
            let machines = ctx
                .call(&Req::get(format!("{}/machines", base(&sel))))
                .await
                .map_err(|_| crate::home::unreadable("the machines"))?;
            let groups: Vec<&str> = machines
                .get("groups")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                // iii cloud's own pods have no restart.
                .filter(|g| g.get("platform").and_then(Value::as_bool) != Some(true))
                .filter_map(|g| g.get("name").and_then(Value::as_str))
                .filter(|g| crate::place::plain(g))
                .collect();
            if !groups.contains(&group.as_str()) {
                return Err(CloudError::invalid(format!(
                    "{} has no such group to restart. It has: {}",
                    sel.env.name,
                    groups.join(", ")
                )));
            }
            (group.clone(), format!("/machines/groups/{group}/restart"))
        }
    };
    let permit = power::may(
        ctx,
        &handoff.id,
        Action {
            act: Act::Restart,
            target: target.clone(),
            why: Some(request.why),
            expected_serving: request.expected_serving,
            commit: None,
            value: None,
        },
    )
    .await?;
    let req = Req::post(format!("{}{path}", base(&permit.sel)), json!({}));
    let asked = ctx.cloud_time();
    let out = write(ctx, &permit, req).await;
    let out = finished(
        permit,
        out.map(|_| match engine {
            // It answers when the restart is only scheduled (D-234).
            true => "iii cloud took the restart of the engine: it was not ready again yet.".into(),
            false => {
                format!("iii cloud took the restart of {target}: it was not ready again yet.")
            }
        }),
    );
    // What it changed serves once that is ready again.
    if out.is_ok() {
        crate::verify::restarted(ctx, &handoff.id, &target, asked);
    }
    out
}

/// `iii-cloud::auto::set`: a variable the app reads. What is or looks like a secret stays the person's.
pub async fn set(ctx: &Arc<Ctx>, request: AutoSetRequest) -> Res<AutoActed> {
    let name = request.name.as_str();
    let refuse =
        |code: &str, why: &str| CloudError::new(code, format!("{why} Nothing was changed."));
    if name.starts_with("IIICLOUD_") || name.starts_with("III_") {
        return Err(refuse(
            "RESERVED_NAME",
            &format!("{name} is iii cloud's own."),
        ));
    }
    if !crate::secret::valid_name(name) {
        return Err(CloudError::invalid("name is not a variable's name"));
    }
    if request.value.is_empty() || request.value.contains(['\0', '\n', '\r']) {
        return Err(CloudError::invalid("value is one line, and not empty"));
    }
    // It was read with its secret hidden: saved like that, the app would lose it.
    if request.value.contains(crate::redact::HIDDEN) {
        return Err(refuse(
            "SECRET_IS_THE_PERSONS",
            &format!(
                "A part of {name} is hidden from you: only the person changes it. Ask with `iii-cloud::secret`."
            ),
        ));
    }
    let Standing { handoff, sel } = power::stands(
        ctx,
        &request.handoff_id,
        &Caller::asking(ctx).await,
        For::Act,
    )
    .await?;
    let secret = || {
        refuse(
            "SECRET_IS_THE_PERSONS",
            &format!(
                "{name} is a secret, or reads like one: only the person sets it. Ask with `iii-cloud::secret`."
            ),
        )
    };
    let known = crate::home::secrets(ctx, &crate::home::env_dirs(&handoff));
    let tells = |v: &str| {
        crate::console::credential_like(&json!(v)) || crate::redact::redact(v, &known) != v
    };
    if crate::console::secret_key(name) || tells(&request.value) {
        return Err(secret());
    }
    if crate::local::database_shaped(name) {
        return Err(refuse(
            "DATABASE_FROM_CLOUD",
            &format!("{name} is the database's, and iii cloud gives it."),
        ));
    }
    match crate::values::may_save(&ctx.conn().await, &sel) {
        SaveAllowed::Ok => {}
        SaveAllowed::ApiKey => {
            return Err(refuse(
                "NEEDS_BROWSER_SIGN_IN",
                "An API key can't change a variable: the person signs in with the browser first.",
            ));
        }
        SaveAllowed::Role => {
            return Err(refuse(
                "ROLE_REQUIRED",
                "Changing production's values takes Owner or Admin.",
            ));
        }
    }
    let stored = crate::values::stored(ctx, &sel.team_id, &sel.env.id)
        .await
        .ok_or_else(|| crate::home::unreadable("its variables"))?;
    let before = stored.get(name);
    if before.is_some_and(|s| s.kind != "variable") {
        return Err(secret());
    }
    let manifest = crate::values::manifest_of(ctx, &sel, None)?;
    let file = crate::local::Manifest::load(&sel.workspace, Some(&manifest));
    if file.as_ref().is_some_and(|m| m.binds(name)) {
        return Err(refuse(
            "BOUND_BY_CLOUD",
            &format!("iii cloud sets {name} at each deploy."),
        ));
    }
    // In production the code that serves is not the agent's copy: a name it only just wrote there means nothing yet.
    let read = file.is_some_and(|m| m.reads().iter().any(|u| u.name == name));
    if !before.is_some_and(|s| s.set) && (sel.env.production || !read) {
        return Err(refuse(
            "NOT_READ_BY_FILE",
            &format!("{} has no variable {name} to change.", sel.env.name),
        ));
    }
    let was = before.and_then(|s| s.value.clone());
    if was.as_deref() == Some(request.value.as_str()) {
        return Err(refuse(
            "ALREADY_SET",
            &format!("{name} already has that value."),
        ));
    }
    let permit = power::may(
        ctx,
        &handoff.id,
        Action {
            act: Act::Set,
            target: name.to_string(),
            why: Some(request.why),
            expected_serving: request.expected_serving,
            commit: None,
            value: Some(request.value.clone()),
        },
    )
    .await?;
    // What to put back. A value that reads like a secret is not written down.
    permit.was(was.filter(|v| !tells(v) && crate::settings::shown(name, v).is_none()));
    let req = Req {
        verb: Some(Verb::PUT),
        ..Req::post(
            format!("{}/variables/{name}", base(&permit.sel)),
            json!({"type": "variable", "value": request.value}),
        )
    };
    let out = write(ctx, &permit, req).await;
    if out.as_ref().is_err_and(|e| {
        e.status.is_some_and(|s| (400..500).contains(&s)) || e.code == "HANDOFF_ENDED"
    }) {
        return finished(permit, out.map(|_| String::new()));
    }
    // Written, or nobody knows: the checks before it read other values.
    crate::secret::mark_values_saved(ctx, &sel.env.id);
    crate::status::refresh_variables(ctx, &sel).await;
    let now = out
        .as_ref()
        .is_ok_and(|v| v.get("applies").and_then(Value::as_str) == Some("live"));
    let out = finished(permit, out.map(|v| applies(&v, name)));
    if now && out.is_ok() {
        crate::verify::start(ctx, &handoff.id, None, ctx.cloud_time());
    }
    out
}

/// When the app reads it, in iii cloud's words turned into a sentence.
fn applies(v: &Value, name: &str) -> String {
    let when = v.get("applies").and_then(Value::as_str).unwrap_or_default();
    match (when, when.strip_prefix("after_restart:")) {
        (_, Some(groups)) if !groups.is_empty() => {
            format!("{name} is set. It is read after {groups} restarts.")
        }
        ("live", _) => format!("{name} is set, and read now."),
        ("next_deployment", _) => format!("{name} is set. The next deployment reads it."),
        _ => format!("{name} is set."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_went_live_is_gone_back_to() {
        let d = |status: &str, stages: Value| json!({"status": status, "stages": stages});
        assert!(served(&d("ready", json!([]))));
        assert!(served(&d(
            "replaced",
            json!([{"status": "passed"}, {"status": "skipped"}])
        )));
        // Another was sent before this one ran.
        assert!(!served(&d("replaced", json!([]))));
        assert!(!served(&d(
            "replaced",
            json!([{"status": "passed"}, {"status": "pending"}])
        )));
        for s in [
            "failed",
            "canceled",
            "queued",
            "in_progress",
            "needs_action",
        ] {
            assert!(!served(&d(s, json!([{"status": "passed"}]))), "{s}");
        }
    }

    #[test]
    fn a_variable_says_when_it_is_read() {
        let at = |v: &str| applies(&json!({"applies": v}), "POOL_SIZE");
        assert_eq!(
            at("after_restart:web"),
            "POOL_SIZE is set. It is read after web restarts."
        );
        assert_eq!(at("live"), "POOL_SIZE is set, and read now.");
        assert_eq!(applies(&Value::Null, "A"), "A is set.");
    }
}
