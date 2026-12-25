//! Each screen on the project its person opened there (D-226): what another screen, an agent or the CLI takes up is the
//! machine's, and a call that says its environment (`_screen`) finds its own project where the one in use is.

mod support;

use iii_cloud::in_use::{about, of_a_call, on};
use iii_cloud::power::Caller;
use iii_cloud::project::{forget, use_project};
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::live::*;
use support::real_engine::{RealEngine, call};
use support::repo::{ENV, TEAM};
use wiremock::matchers::path;
use wiremock::{Mock, ResponseTemplate};

const PC: &str = "browser:0a1b2c3d";
const PHONE: &str = "ide-android-4f2a9c1e7b30-0a1b2c3d";

fn takes(folder: &std::path::Path, environment: &str, project: Option<&str>) -> UseRequest {
    UseRequest {
        path: folder.to_string_lossy().into(),
        environment_id: Some(environment.into()),
        mode: WorkspaceMode::Worktree,
        cloud_project_id: project.map(str::to_owned),
        from: None,
        source: None,
    }
}

/// shop is in use, taken up on the computer; the phone takes up courier's staging; an agent, its production.
async fn world() -> Setup {
    let s = setup().await;
    let project = |id: &str, name: &str, repository: &str| {
        json!({ "id": id, "name": name, "endpoint_slug": name,
            "repository": { "id": 1, "full_name": repository, "default_branch": "main" } })
    };
    let shop = json!({ "id": ENV, "project_id": "p", "name": "production", "production": true, "branch": "main",
        "manifest": "worker-compose.yaml", "url": null, "settings": {} });
    let all = json!({ "projects": [project("p", "shop", "ada/hello-iii"),
        project(COURIER_PROJECT, "courier", "acme/courier")] });
    let team = format!("/api/v1/teams/{TEAM}");
    let answers = [
        (
            "/api/v1/me".to_owned(),
            json!({ "id": "u1", "teams": [{ "id": TEAM, "name": "acme", "slug": "acme" }] }),
        ),
        (format!("{team}/projects"), all),
        (
            format!("{team}/projects/p/environments"),
            json!({ "environments": [shop] }),
        ),
    ];
    for (at, body) in answers {
        let answer = ResponseTemplate::new(200).set_body_json(body);
        Mock::given(path(at))
            .respond_with(answer)
            .mount(&s.server)
            .await;
    }
    for of in [
        takes(&s.shop.checkout, ENV, Some("p")),
        takes(&s.checkout, STAGING, Some(COURIER_PROJECT)),
        takes(&s.checkout, COURIER, Some(COURIER_PROJECT)),
    ] {
        use_project(&s.h.ctx, of).await.unwrap();
    }
    s
}

/// `work`, as the registration of `id` serves a call of `caller` with this payload.
async fn called<T>(
    s: &Setup,
    id: &str,
    caller: Caller,
    payload: Value,
    work: impl Future<Output = T>,
) -> T {
    let of = |state: &iii_cloud::store::State| of_a_call(state, id, &caller, &payload);
    let of = s.h.ctx.store.read(of);
    on(of, Box::pin(work)).await
}

async fn on_a_screen<T>(s: &Setup, at: &str, work: impl Future<Output = T>) -> T {
    let screen = Caller::Screen(PC.into());
    called(
        s,
        "iii-cloud::status",
        screen,
        json!({ "_screen": at }),
        work,
    )
    .await
}

fn in_use(s: &Setup) -> Option<String> {
    s.h.ctx.store.read(|s| {
        let project = s.project.as_ref()?;
        project.environment.as_ref().map(|e| e.id.clone())
    })
}

#[tokio::test]
async fn each_screen_has_its_own_project_and_an_agent_has_the_machines() {
    let s = world().await;
    assert_eq!(in_use(&s).as_deref(), Some(COURIER));
    for at in [ENV, STAGING, COURIER] {
        assert_eq!(
            on_a_screen(&s, at, async { in_use(&s) }).await.as_deref(),
            Some(at)
        );
        let status = iii_cloud::status::status(&s.h.ctx, StatusRequest::default());
        let status = on_a_screen(&s, at, status).await.unwrap();
        let project = status.project.unwrap();
        assert_eq!(project.environment.unwrap().id, at);
        let repository = if at == ENV {
            "ada/hello-iii"
        } else {
            "acme/courier"
        };
        assert_eq!(project.repository, repository);
    }
    // Whatever an agent writes, it goes by the machine; and who says no place.
    let told = json!({ "_screen": ENV });
    let agent = Caller::Agent(Some("s-1".into()));
    for (caller, payload) in [(agent, told), (Caller::Screen(PC.into()), json!({}))] {
        let seen = called(&s, "iii-cloud::status", caller, payload, async {
            in_use(&s)
        })
        .await;
        assert_eq!(seen.as_deref(), Some(COURIER));
    }
    assert_eq!(in_use(&s).as_deref(), Some(COURIER));
}

#[tokio::test]
async fn what_a_screen_does_is_in_its_project_and_nothing_of_the_machines_moves() {
    let s = world().await;
    let ctx = &s.h.ctx;
    let whole = |s: &iii_cloud::store::State| {
        serde_json::to_value((&s.project, &s.variables, &s.pr, &s.check, &s.refreshed_at)).unwrap()
    };
    let before = ctx.store.read(whole);
    let check = iii_cloud::check::check(ctx, CheckRequest::default());
    let check = on_a_screen(&s, ENV, check).await.unwrap();
    assert_eq!(check.environment_id, ENV);
    let refresh = StatusRequest {
        refresh: Some(true),
    };
    let status = iii_cloud::status::status(ctx, refresh);
    let status = on_a_screen(&s, ENV, status).await.unwrap();
    assert_eq!(status.check.map(|c| c.id), Some(check.id.clone()));
    assert_eq!(ctx.store.read(whole), before);

    // The other way: a check of what the machine has is not the screen's.
    let machines = iii_cloud::check::check(ctx, CheckRequest::default())
        .await
        .unwrap();
    assert_eq!(machines.environment_id, COURIER);
    let its = on_a_screen(&s, ENV, async { ctx.store.read(|s| s.check.clone()) }).await;
    assert_eq!(its.map(|c| c.id), Some(check.id));
    // And it is all there when the worker starts again.
    let again = s.h.again().await;
    let kept = again
        .store
        .read(|s| s.on_screen.keys().cloned().collect::<Vec<_>>());
    assert_eq!(kept.len(), 2, "{kept:?}");
}

/// An agent brings the person's commits into the copy of a fix, which is on a screen and not in use on the machine.
#[tokio::test]
async fn what_a_copy_took_of_the_folder_is_known_on_the_screen_that_shows_it() {
    let s = world().await;
    let store = &s.h.ctx.store;
    let copy = |s: &iii_cloud::store::State| s.project.clone().unwrap().workspace.unwrap();
    let shown = on_a_screen(&s, ENV, async { store.read(copy) }).await;
    let machines = store.read(copy);
    let used = store.update(|s| s.took_from_source(&shown.path, "c0ffee"));
    assert!(!used, "the machine has another copy in use");
    let after = on_a_screen(&s, ENV, async { store.read(copy) }).await;
    assert_eq!(after.source_sha.as_deref(), Some("c0ffee"));
    assert_eq!(store.read(copy), machines);
}

#[tokio::test]
async fn a_screen_whose_project_is_not_kept_has_none_and_never_the_machines() {
    let s = world().await;
    let ctx = &s.h.ctx;
    let status = iii_cloud::status::status(ctx, StatusRequest::default());
    let status = on_a_screen(&s, "e-gone", status).await.unwrap();
    assert!(status.project.is_none() && status.check.is_none());
    let checks = ctx.store.read(|s| s.checks.len());
    let check = iii_cloud::check::check(ctx, CheckRequest::default());
    let refused = on_a_screen(&s, "e-gone", check).await.unwrap_err();
    assert_eq!(refused.code, "NO_PROJECT");
    assert_eq!(ctx.store.read(|s| s.checks.len()), checks);
    assert_eq!(in_use(&s).as_deref(), Some(COURIER));
}

/// Taking a project up, from any screen, is what the machine has in use from there on.
#[tokio::test]
async fn a_project_taken_up_on_a_screen_is_the_machines() {
    let s = world().await;
    let of = takes(&s.shop.checkout, ENV, None);
    let screen = Caller::Screen(PC.into());
    let told = json!({ "_screen": STAGING });
    let done = called(
        &s,
        "iii-cloud::project::use",
        screen,
        told,
        use_project(&s.h.ctx, of),
    );
    done.await.unwrap();
    assert_eq!(in_use(&s).as_deref(), Some(ENV));
    for at in [STAGING, COURIER] {
        assert_eq!(
            on_a_screen(&s, at, async { in_use(&s) }).await.as_deref(),
            Some(at)
        );
    }
}

/// What goes on for a fix is about its environment, wherever the machine is by then.
#[tokio::test]
async fn what_is_about_an_environment_finds_it_while_a_screen_may_be_on_it() {
    let s = world().await;
    assert_eq!(about(ENV, async { in_use(&s) }).await.as_deref(), Some(ENV));
    // With nothing kept of it, as the machine has it: that work asks whose it is by itself.
    assert_eq!(
        about("e-gone", async { in_use(&s) }).await.as_deref(),
        Some(COURIER)
    );
}

#[tokio::test]
async fn a_project_removed_from_this_machine_is_on_no_screen() {
    let s = world().await;
    let shop = s.h.ctx.store.read(|s| {
        let r = s
            .recent_projects
            .iter()
            .find(|r| r.environment_id.as_deref() == Some(ENV));
        r.cloned().unwrap()
    });
    let request = ProjectForget {
        path: shop.path,
        cloud_project_id: shop.cloud_project_id,
        confirm: Some(true),
    };
    forget(&s.h.ctx, request).await.unwrap();
    assert_eq!(on_a_screen(&s, ENV, async { in_use(&s) }).await, None);
    assert_eq!(
        on_a_screen(&s, STAGING, async { in_use(&s) })
            .await
            .as_deref(),
        Some(STAGING)
    );
    assert_eq!(in_use(&s).as_deref(), Some(COURIER));
}

/// Two screens and an agent through a real engine (`III_ENGINE_BIN`; skipped when unset): the registration reads
/// `_screen`, and the engine says who calls.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_screens_and_an_agent_at_once() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipped: III_ENGINE_BIN unset (the real-engine test did not run)");
        return;
    };
    let s = world().await;
    let iii = engine.client("iii-cloud").await;
    support::screens::register(&iii, &s);
    let pc = support::screens::screen(&engine, PC).await;
    let phone = support::screens::screen(&engine, PHONE).await;
    engine.function(&pc, "iii-cloud::project::use").await;
    let of = |v: &Value| {
        v["project"]["environment"]["id"]
            .as_str()
            .map(str::to_owned)
    };
    for round in 0..6 {
        // An agent, or the CLI, takes up one and the other meanwhile.
        let (folder, environment, project) = match round % 2 {
            0 => (&s.checkout, COURIER, Some(COURIER_PROJECT)),
            _ => (&s.shop.checkout, ENV, None),
        };
        let taken = use_project(&s.h.ctx, takes(folder, environment, project));
        let ask = |at: &str| json!({ "_screen": at, "refresh": round % 3 == 0 });
        let (taken, one, two) = tokio::join!(
            taken,
            call(&pc, "iii-cloud::status", ask(ENV)),
            call(&phone, "iii-cloud::status", ask(STAGING)),
        );
        taken.unwrap();
        assert_eq!(of(&one.unwrap()).as_deref(), Some(ENV));
        assert_eq!(of(&two.unwrap()).as_deref(), Some(STAGING));
        assert_eq!(in_use(&s).as_deref(), Some(environment));
    }
}

/// The history keeps the newest checks of all environments; what a screen shows is there however many came after.
#[tokio::test]
async fn the_check_of_a_screen_outlives_many_of_other_environments() {
    let s = world().await;
    let ctx = &s.h.ctx;
    let check = iii_cloud::check::check(ctx, CheckRequest::default());
    let check = on_a_screen(&s, ENV, check).await.unwrap();
    ctx.store.update(|s| {
        for n in 0..25 {
            let other = Check {
                id: format!("other-{n}"),
                environment_id: "e-other".into(),
                commit: format!("commit-{n}"),
                ..check.clone()
            };
            s.put_check_for(other, false);
        }
    });
    let its = on_a_screen(&s, ENV, async { ctx.store.read(|s| s.check.clone()) }).await;
    assert_eq!(its.map(|c| c.id), Some(check.id));
}
