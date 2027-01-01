//! The reads behind the native UI: each answers a whole screen with one or two
//! gh calls and typed facts, where the wrappers in [`crate::functions`] hand
//! gh's own JSON on.
//!
//! They call nothing after they run: a screen left open reads every minute,
//! and a video comes in a hundred parts, which would bury what agents did in
//! `github::on-called`'s feed.

pub mod artifacts;
pub mod facts;
pub mod files;
pub mod found;
pub mod gh;
pub mod item;
mod kept;
pub mod linked;
pub mod media;
pub mod overview;
pub mod pending;
mod small;
pub mod stacks;
pub(crate) mod who;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config::Config;
use crate::configuration::ConfigCell;
use crate::functions::{FunctionSpec, spec};

/// Something was written to GitHub: every list is read again.
pub(crate) fn forget() {
    artifacts::LISTS.forget();
    artifacts::WHOLE.forget();
    pending::KEPT.forget();
    overview::KEPT.forget();
    overview::KEPT_CHOICES.forget();
    item::KEPT.forget();
    files::KEPT.forget();
}

fn register<Req, Resp, F, Fut>(
    iii: &IIIClient,
    cell: &ConfigCell,
    id: &'static str,
    desc: &'static str,
    read: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Config>, Req) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Result<Resp, Error>> + Send,
{
    let cell = cell.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: Req| {
            let (cell, read) = (cell.clone(), read.clone());
            async move {
                let cfg = cell.read().await.clone();
                read(cfg, req).await
            }
        })
        .description(desc)
        .metadata(crate::titles::metadata(id)),
    );
}

/// Register the reads. Keep in lockstep with [`catalog`].
pub fn register_all(iii: &IIIClient, cell: &ConfigCell) {
    register(
        iii,
        cell,
        pending::PENDING_ID,
        pending::PENDING_DESC,
        |c, r| async move { pending::pending(&c, &r).await },
    );
    register(
        iii,
        cell,
        pending::RECENT_ID,
        pending::RECENT_DESC,
        |c, r| async move { pending::recent(&c, &r).await },
    );
    register(
        iii,
        cell,
        pending::OPTIONS_ID,
        pending::OPTIONS_DESC,
        |c, _: pending::OptionsRequest| async move { pending::options(&c).await },
    );
    register(
        iii,
        cell,
        overview::OVERVIEW_ID,
        overview::OVERVIEW_DESC,
        |c, r| async move { overview::overview(&c, &r).await },
    );
    register(
        iii,
        cell,
        overview::CHOICES_ID,
        overview::CHOICES_DESC,
        |c, r| async move { overview::choices(&c, &r).await },
    );
    register(
        iii,
        cell,
        item::ITEM_ID,
        item::ITEM_DESC,
        |c, r| async move { item::item(&c, &r).await },
    );
    register(
        iii,
        cell,
        files::FILES_ID,
        files::FILES_DESC,
        |c, r| async move { files::files(&c, &r).await },
    );
    register(
        iii,
        cell,
        files::FAILED_LOG_ID,
        files::FAILED_LOG_DESC,
        |c, r| async move { files::failed_log(&c, &r).await },
    );
    register(
        iii,
        cell,
        artifacts::ARTIFACTS_ID,
        artifacts::ARTIFACTS_DESC,
        |c, r| async move { artifacts::artifacts(&c, &r).await },
    );
    register(
        iii,
        cell,
        artifacts::ARTIFACT_ID,
        artifacts::ARTIFACT_DESC,
        |c, r| async move { artifacts::artifact(&c, &r).await },
    );
    register(
        iii,
        cell,
        media::MEDIA_ID,
        media::MEDIA_DESC,
        |c, r| async move { media::media(&c, &r).await },
    );
    register(
        iii,
        cell,
        linked::LINKED_ID,
        linked::LINKED_DESC,
        |c, r| async move { linked::read(&c, &r).await },
    );
    register(
        iii,
        cell,
        found::FIND_ID,
        found::FIND_DESC,
        |c, r| async move { found::find(&c, &r).await },
    );
}

/// The wire surface of the reads, in registration order.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<pending::PendingRequest, pending::PendingResponse>(
            pending::PENDING_ID,
            pending::PENDING_DESC,
        ),
        spec::<pending::RecentRequest, pending::RecentResponse>(
            pending::RECENT_ID,
            pending::RECENT_DESC,
        ),
        spec::<pending::OptionsRequest, pending::OptionsResponse>(
            pending::OPTIONS_ID,
            pending::OPTIONS_DESC,
        ),
        spec::<overview::OverviewRequest, overview::OverviewResponse>(
            overview::OVERVIEW_ID,
            overview::OVERVIEW_DESC,
        ),
        spec::<overview::ChoicesRequest, overview::ChoicesResponse>(
            overview::CHOICES_ID,
            overview::CHOICES_DESC,
        ),
        spec::<item::ItemRequest, item::ItemResponse>(item::ITEM_ID, item::ITEM_DESC),
        spec::<files::FilesRequest, files::FilesResponse>(files::FILES_ID, files::FILES_DESC),
        spec::<files::FailedLogRequest, files::FailedLogResponse>(
            files::FAILED_LOG_ID,
            files::FAILED_LOG_DESC,
        ),
        spec::<artifacts::ArtifactsRequest, artifacts::ArtifactsResponse>(
            artifacts::ARTIFACTS_ID,
            artifacts::ARTIFACTS_DESC,
        ),
        spec::<artifacts::ArtifactRequest, artifacts::ArtifactResponse>(
            artifacts::ARTIFACT_ID,
            artifacts::ARTIFACT_DESC,
        ),
        spec::<media::MediaRequest, media::MediaResponse>(media::MEDIA_ID, media::MEDIA_DESC),
        spec::<linked::LinkedRequest, linked::LinkedResponse>(
            linked::LINKED_ID,
            linked::LINKED_DESC,
        ),
        spec::<found::FindRequest, found::FindResponse>(found::FIND_ID, found::FIND_DESC),
    ]
}

/// The GraphQL documents, for a test against GitHub's schema.
#[doc(hidden)]
pub fn documents() -> Vec<(&'static str, String)> {
    vec![
        ("pending", pending::about_query(2, false)),
        ("pending, nothing chosen", pending::about_query(0, true)),
        ("pending, a later page", pending::about_query(0, false)),
        ("pending, pull requests", pending::search_query("PullCard")),
        (
            "pending, their text",
            pending::search_query(pending::PARTS[0]),
        ),
        (
            "pending, how they merge",
            pending::search_query(pending::PARTS[1]),
        ),
        (
            "pending, their checks",
            pending::search_query(pending::PARTS[2]),
        ),
        ("pending, issues", pending::search_query("IssueCard")),
        ("pending, dates", pending::DATES_QUERY.into()),
        ("pending, merges", pending::MERGES_QUERY.into()),
        ("recent", pending::RECENT_QUERY.into()),
        ("overview", overview::query(false)),
        ("overview, searched", overview::query(true)),
        ("choices", overview::choices_query(false)),
        ("choices, for a pull request", overview::choices_query(true)),
        ("item", item::query(item::ASKS[0])),
        ("item, its last run", item::last_run_query()),
        ("files", files::query(item::ASKS[0])),
        ("files, more", files::VIEWED.into()),
        ("pull id", crate::functions::writes::PULL_ID_QUERY.into()),
        ("viewed", crate::functions::writes::viewed_mutation(true)),
        (
            "not viewed",
            crate::functions::writes::viewed_mutation(false),
        ),
        ("artifacts", artifacts::COMMITS_QUERY.into()),
        (
            "branch start",
            crate::functions::commits::START_QUERY.into(),
        ),
        (
            "branch create",
            crate::functions::commits::BRANCH_MUTATION.into(),
        ),
        ("branch tip", crate::functions::commits::TIP_QUERY.into()),
        (
            "commit create",
            crate::functions::commits::COMMIT_MUTATION.into(),
        ),
        ("linked items", linked::query(2, "github.com")),
        ("linked items, elsewhere", linked::query(1, "ghe.example")),
        ("linked chains", stacks::chains_query(2, "github.com")),
        (
            "linked chains, elsewhere",
            stacks::chains_query(1, "ghe.example"),
        ),
        ("linked find", found::find_query("github.com")),
        ("own host", who::HOST_QUERY.into()),
    ]
}

/// The reads and the writes against `tests/fixtures/demo-gh.py`, a gh that
/// carries out the queries over one day of a company that does not exist.
#[cfg(all(test, unix))]
mod demo {
    use std::path::PathBuf;
    use std::sync::LazyLock;

    use chrono::{Duration, NaiveDate, Utc};
    use serde_json::{Map, Value, json};

    use super::*;
    use crate::functions::{issue, pr, writes};

    /// The day is always yesterday: what waits goes back 30 days from now, and
    /// one of a fixed date would be past that some day.
    static YESTERDAY: LazyLock<NaiveDate> =
        LazyLock::new(|| (Utc::now() - Duration::days(1)).date_naive());
    /// The date it has in `native-ui/test/day.json`.
    const WRITTEN: NaiveDate = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();

    /// A moment of the day.
    fn at(time: &str) -> String {
        format!("{}T{time}Z", *YESTERDAY)
    }

    /// An answer with the dates that `day.json` has for them.
    fn as_written(answer: &Value) -> Value {
        let days = || (-60..=60).map(Duration::days);
        let mark = |by: Duration| format!("<{}>T", by.num_days());
        let mut text = answer.to_string();
        // To a mark first: a date of the one may also be one of the other.
        for by in days() {
            text = text.replace(&format!("{}T", *YESTERDAY + by), &mark(by));
        }
        for by in days() {
            text = text.replace(&mark(by), &format!("{}T", WRITTEN + by));
        }
        serde_json::from_str(&text).unwrap()
    }

    /// One day at a time: what is kept belongs to one login, and these are
    /// several.
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    struct Day {
        cfg: Config,
        state: PathBuf,
        _dir: tempfile::TempDir,
        _one: tokio::sync::MutexGuard<'static, ()>,
    }

    impl Day {
        async fn new() -> Self {
            let one = ONE.lock().await;
            let dir = tempfile::tempdir().unwrap();
            let state = dir.path().join("state.json");
            std::fs::write(&state, json!({ "now": at("17:26:00") }).to_string()).unwrap();
            let mut cfg = Config {
                gh_executable: concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/demo-gh.py")
                    .into(),
                token: state.to_str().unwrap().into(),
                ..Default::default()
            };
            cfg.media.path = dir.path().join("media").to_str().unwrap().into();
            Self {
                cfg,
                state,
                _dir: dir,
                _one: one,
            }
        }

        /// Change the state by hand.
        fn change(&self, with: impl FnOnce(&mut Value)) {
            let mut state: Value =
                serde_json::from_str(&std::fs::read_to_string(&self.state).unwrap()).unwrap();
            with(&mut state);
            std::fs::write(&self.state, state.to_string()).unwrap();
        }

        /// What it warned about, if it did.
        async fn gh(&self, args: Vec<String>) -> String {
            let out = gh::run(&self.cfg, &args, None).await.unwrap();
            assert_eq!(out.exit_code, Some(0), "{args:?}: {}", out.stderr);
            out.stderr.trim().to_string()
        }

        /// How it failed.
        async fn refused(&self, args: Vec<String>) -> String {
            let out = gh::run(&self.cfg, &args, None).await.unwrap();
            assert_ne!(out.exit_code, Some(0), "{args:?}");
            out.stderr.trim().to_string()
        }

        async fn pending(&self) -> pending::PendingResponse {
            forget();
            let r = asked(json!({}));
            pending::pending(&self.cfg, &r).await.unwrap()
        }

        async fn item(&self, repo: &str, number: u64) -> item::ItemResponse {
            forget();
            let r = json!({ "repo": repo, "number": number });
            item::item(&self.cfg, &asked(r)).await.unwrap()
        }
    }

    fn asked<T: DeserializeOwned>(v: Value) -> T {
        serde_json::from_value(v).unwrap()
    }

    fn numbers(p: &pending::PendingResponse) -> Vec<u64> {
        p.order.iter().map(|r| r.number).collect()
    }

    /// The answers of the day, which are also what the native UI's tests are
    /// given (`native-ui/test/day.json`).
    #[tokio::test]
    async fn the_day_answers_as_recorded() {
        let day = Day::new().await;
        let cfg = &day.cfg;
        let mut calls = Map::new();
        let mut add = |id: &str, payload: Value, answer: Value| {
            let mut answer = answer;
            if let Some(answer) = answer.as_object_mut()
                && answer.contains_key("read_at")
            {
                answer.insert("read_at".into(), json!(at("17:26:00")));
            }
            calls.insert(format!("{id} {payload}"), answer);
        };
        let whole = |v: Result<Value, serde_json::Error>| v.unwrap();
        let r = json!({});
        let got = pending::pending(cfg, &asked(r.clone())).await.unwrap();
        assert_eq!(numbers(&got), [482, 96, 212, 477, 95, 478, 205]);
        add(pending::PENDING_ID, r, whole(serde_json::to_value(got)));
        let r = json!({});
        let got = pending::recent(cfg, &asked(r.clone())).await.unwrap();
        add(pending::RECENT_ID, r, whole(serde_json::to_value(got)));
        let got = pending::options(cfg).await.unwrap();
        assert_eq!(got.options[0].value, "any");
        assert_eq!(got.options.len(), 5);
        add(
            pending::OPTIONS_ID,
            json!({}),
            whole(serde_json::to_value(got)),
        );
        for r in [
            json!({ "repo": "acme/shop" }),
            json!({ "repo": "acme/shop", "closed": true }),
            json!({ "repo": "acme/shop", "search": "address" }),
            json!({ "repo": "acme/mailer" }),
            json!({ "repo": "acme/billing" }),
            json!({ "repo": "acme/docs" }),
        ] {
            let got = overview::overview(cfg, &asked(r.clone())).await.unwrap();
            add(overview::OVERVIEW_ID, r, whole(serde_json::to_value(got)));
        }
        let r = json!({ "repo": "acme/shop" });
        let got = overview::choices(cfg, &asked(r.clone())).await.unwrap();
        add(overview::CHOICES_ID, r, whole(serde_json::to_value(got)));
        for (repo, number) in [
            ("acme/shop", 482),
            ("acme/shop", 478),
            ("acme/shop", 477),
            ("acme/mailer", 96),
            ("acme/mailer", 95),
            ("acme/billing", 212),
            ("acme/billing", 205),
            ("acme/shop", 475),
        ] {
            let r = json!({ "number": number, "repo": repo });
            let got = item::item(cfg, &asked(r.clone())).await.unwrap();
            add(item::ITEM_ID, r, whole(serde_json::to_value(got)));
        }
        for (repo, number) in [
            ("acme/shop", 482),
            ("acme/mailer", 96),
            ("acme/billing", 212),
        ] {
            let r = json!({ "number": number, "patches": true, "repo": repo });
            let got = files::files(cfg, &asked(r.clone())).await.unwrap();
            add(files::FILES_ID, r, whole(serde_json::to_value(got)));
        }
        let r = json!({ "repo": "acme/shop", "run_id": 482001 });
        let got = files::failed_log(cfg, &asked(r.clone())).await.unwrap();
        add(files::FAILED_LOG_ID, r, whole(serde_json::to_value(got)));
        let r = json!({ "number": 482, "repo": "acme/shop" });
        let got = artifacts::artifacts(cfg, &asked(r.clone())).await.unwrap();
        add(artifacts::ARTIFACTS_ID, r, whole(serde_json::to_value(got)));
        for (artifact, version) in [(1, None), (1, Some(1)), (1, Some(2)), (2, None), (3, None)] {
            let mut r = json!({ "artifact": artifact, "number": 482, "repo": "acme/shop" });
            if let Some(version) = version {
                r["version"] = json!(version);
            }
            let got = artifacts::artifact(cfg, &asked(r.clone())).await.unwrap();
            add(artifacts::ARTIFACT_ID, r, whole(serde_json::to_value(got)));
        }
        let actual = as_written(&Value::Object(calls));
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/native-ui/test/day.json");
        if std::env::var("UPDATE_GOLDENS").as_deref() == Ok("1") {
            std::fs::create_dir_all(concat!(env!("CARGO_MANIFEST_DIR"), "/native-ui/test"))
                .unwrap();
            let text = serde_json::to_string_pretty(&actual).unwrap() + "\n";
            std::fs::write(path, text).unwrap();
            return;
        }
        // What it says, not how it is laid out: biome formats the file.
        let expected = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            serde_json::from_str::<Value>(&expected).ok() == Some(actual),
            "the answers changed: UPDATE_GOLDENS=1 cargo test, then biome check --write, then review native-ui/test/day.json"
        );
    }

    #[tokio::test]
    async fn what_was_done_no_longer_waits() {
        let day = Day::new().await;
        assert_eq!(numbers(&day.pending().await).len(), 7);
        // An approval.
        let review = asked(json!({ "repo": "acme/billing", "number": 212, "event": "approve" }));
        day.gh(pr::review_args(&review)).await;
        // A failed check that runs again.
        day.gh(gh::args([
            "run",
            "rerun",
            "482001",
            "--failed",
            "-R",
            "acme/shop",
        ]))
        .await;
        let left = day.pending().await;
        assert_eq!(numbers(&left), [96, 477, 95, 478, 205]);
        let item = day.item("acme/shop", 482).await;
        let checks = item.card.pr.as_ref().unwrap().checks.clone();
        assert_eq!((checks.passed, checks.running, checks.failed), (4, 1, 0));
        // It passed, and the merge closes the issue tied to it.
        day.change(|s| s["now"] = json!(at("17:28:00")));
        let left = day.pending().await;
        assert_eq!(numbers(&left)[0], 482);
        assert!(
            left.repos[0]
                .items
                .iter()
                .any(|c| c.pr.as_ref().is_some_and(|p| p.ready))
        );
        let merge = asked(
            json!({ "repo": "acme/shop", "number": 482, "method": "squash", "head_sha": item.card.pr.unwrap().head_sha }),
        );
        day.gh(pr::merge_args(&merge)).await;
        assert_eq!(numbers(&day.pending().await), [96, 477, 95, 205]);
        assert_eq!(day.item("acme/shop", 478).await.card.state, "CLOSED");
        assert_eq!(day.item("acme/shop", 482).await.card.state, "MERGED");
    }

    /// GitHub says UNKNOWN of a pull request until it has worked out whether it
    /// merges, which it starts to do when somebody asks.
    #[tokio::test]
    async fn a_page_waits_for_what_github_is_working_out() {
        let day = Day::new().await;
        day.pending().await;
        // #482 has nothing against it any more: it can be merged.
        day.gh(gh::args([
            "run",
            "rerun",
            "482001",
            "--failed",
            "-R",
            "acme/shop",
        ]))
        .await;
        day.change(|s| {
            s["now"] = json!(at("17:28:00"));
            s["unsettled"] = json!(1);
        });
        let r = day.pending().await;
        assert_eq!(numbers(&r)[0], 482);
        assert_eq!((r.left_out, r.problems.len()), (0, 0));
        // It takes longer than a page waits: the page says what it lacks, and
        // does not stand for as long as others do.
        day.change(|s| s["unsettled"] = json!(9));
        let r = day.pending().await;
        assert!(!numbers(&r).contains(&482));
        assert_eq!((r.left_out, r.problems[0].code.as_str()), (1, "unsettled"));
        day.change(|s| s["unsettled"] = json!(0));
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let r = pending::pending(&day.cfg, &asked(json!({}))).await.unwrap();
        assert_eq!((numbers(&r)[0], r.problems.len()), (482, 0));
    }

    /// `n` issues assigned to Ana, all updated at `at`.
    fn many(state: &mut Value, repo: &str, n: u64, at: &str) {
        let items = state["items"].as_array_mut().unwrap();
        let mut one = items
            .iter()
            .find(|i| i["number"] == 478)
            .cloned()
            .expect("the day has #478");
        for number in 1000..1000 + n {
            for (field, value) in [
                ("repo", json!(repo)),
                ("number", json!(number)),
                ("updatedAt", json!(at)),
                ("talk", json!([])),
            ] {
                one[field] = value;
            }
            items.push(one.clone());
        }
    }

    async fn page_before(day: &Day, before: &str) -> pending::PendingResponse {
        let r = asked(json!({ "before": before }));
        pending::pending(&day.cfg, &r).await.unwrap()
    }

    /// The newest issues are all of an organization that wants the token
    /// authorized: more than ten, and more than a hundred.
    #[tokio::test]
    async fn what_an_organization_keeps_does_not_end_the_list() {
        for n in [12, 120] {
            let day = Day::new().await;
            day.pending().await;
            day.change(|s| {
                many(s, "docs", n, &at("17:25:00"));
                s["hidden"] = json!(["acme/docs"]);
            });
            let first = day.pending().await;
            assert_eq!(first.problems[0].code, "saml");
            assert!(first.left_out >= n, "{}", first.left_out);
            let next = first.next.clone().expect("a page after it");
            let after = numbers(&page_before(&day, &next).await);
            for number in [478, 205] {
                assert!(
                    numbers(&first).contains(&number) || after.contains(&number),
                    "#{number} of {n}"
                );
            }
        }
    }

    /// A robot touched them all at once.
    #[tokio::test]
    async fn all_that_was_updated_in_one_second_is_in_the_page() {
        let then = *YESTERDAY - Duration::days(17);
        let at = &format!("{then}T10:00:00Z");
        let day = Day::new().await;
        day.pending().await;
        day.change(|s| many(s, "shop", 25, at));
        let first = day.pending().await;
        assert_eq!(first.next.as_ref(), Some(at));
        let r = page_before(&day, at).await;
        let robots =
            |r: &pending::PendingResponse| numbers(r).into_iter().filter(|n| *n >= 1000).count();
        assert_eq!((robots(&r), r.left_out, r.problems.len()), (25, 0, 0));
        // More than are read at once: it says so.
        day.change(|s| many(s, "billing", 45, at));
        forget();
        let r = page_before(&day, at).await;
        assert_eq!((robots(&r), r.left_out), (50, 20));
        assert_eq!(r.problems[0].code, "too_many");
        assert_eq!(r.next, Some(format!("{then}T09:59:59Z")));
    }

    #[tokio::test]
    async fn the_writes_do_what_they_say() {
        let day = Day::new().await;
        let cfg = &day.cfg;
        // A review with a comment on a line.
        let repo = gh::Repo::from(&"acme/shop".parse().unwrap());
        let comments = [asked(
            json!({ "path": "inventory/src/backoff.ts", "line": 2, "body": "Why 1_000?" }),
        )];
        let (args, stdin) =
            writes::review_with_comments(&repo, 482, "COMMENT", None, None, &comments);
        writes::printed(cfg, &args, Some(stdin)).await.unwrap();
        let item = day.item("acme/shop", 482).await;
        assert_eq!(item.pull.as_ref().unwrap().open_threads, 1);
        // An approval, dismissed.
        let review = asked(json!({ "repo": "acme/shop", "number": 482, "event": "approve" }));
        day.gh(pr::review_args(&review)).await;
        let mine = day
            .item("acme/shop", 482)
            .await
            .pull
            .unwrap()
            .my_review
            .unwrap();
        assert!(mine.approved);
        let dismiss = asked(
            json!({ "repo": "acme/shop", "number": 482, "review_id": mine.id, "message": "Not yet" }),
        );
        day.gh(writes::dismiss_args(&dismiss)).await;
        let item = day.item("acme/shop", 482).await;
        assert!(item.pull.unwrap().my_review.is_none_or(|r| !r.approved));
        // Auto-merge, and back.
        let auto =
            asked(json!({ "repo": "acme/shop", "number": 482, "method": "squash", "auto": true }));
        day.gh(pr::merge_args(&auto)).await;
        assert!(day.item("acme/shop", 482).await.card.pr.unwrap().auto_merge);
        let back = asked(json!({ "repo": "acme/shop", "number": 482 }));
        day.gh(writes::disable_auto_args(&back)).await;
        assert!(!day.item("acme/shop", 482).await.card.pr.unwrap().auto_merge);
        // A file that was read.
        for viewed in [true, false] {
            let r = json!({ "repo": "acme/shop", "number": 482, "path": "inventory/src/sync.ts", "viewed": viewed });
            writes::viewed(cfg, &asked(r)).await.unwrap();
            forget();
            let r = json!({ "repo": "acme/shop", "number": 482, "path": "inventory/src/sync.ts" });
            let got = files::files(cfg, &asked(r)).await.unwrap();
            assert_eq!(got.files[0].viewed, viewed);
        }
        // An issue: labels, people, release, closed and open again.
        let edit = asked(
            json!({ "repo": "acme/shop", "number": 478, "add_labels": ["inventory"], "remove_labels": ["bug"], "remove_assignees": ["@me"], "milestone": "Release 2.4" }),
        );
        day.gh(issue::edit_args(&edit)).await;
        let card = day.item("acme/shop", 478).await.card;
        assert_eq!(
            card.labels
                .iter()
                .map(|l| l.name.as_str())
                .collect::<Vec<_>>(),
            ["checkout", "inventory"]
        );
        assert!(card.assignees.is_empty());
        assert_eq!(card.milestone.unwrap().title, "Release 2.4");
        let close = asked(json!({ "repo": "acme/shop", "number": 478, "reason": "not-planned" }));
        day.gh(issue::close_args(&close)).await;
        let closed = day.item("acme/shop", 478).await;
        assert_eq!(
            (closed.card.state.as_str(), closed.can.reopen),
            ("CLOSED", true)
        );
        let reopen = asked(json!({ "repo": "acme/shop", "number": 478 }));
        day.gh(issue::reopen_args(&reopen)).await;
        assert_eq!(day.item("acme/shop", 478).await.card.state, "OPEN");
        // A merged one, taken back out.
        let revert = asked(json!({ "repo": "acme/shop", "number": 475 }));
        day.gh(writes::revert_args(&revert)).await;
        let got = day.item("acme/shop", 600).await;
        assert!(got.card.title.starts_with("Revert"));
    }

    /// gh ends well with a warning when somebody else was faster: the second
    /// of each here is not on GitHub, nor is what it said.
    #[tokio::test]
    async fn what_was_so_already_is_not_done_again() {
        let day = Day::new().await;
        let issue = |v: Value| -> issue::CloseRequest { asked(v) };
        let close = json!({ "repo": "acme/shop", "number": 478, "comment": "Bye" });
        assert_eq!(day.gh(issue::close_args(&issue(close.clone()))).await, "");
        let said = day.item("acme/shop", 478).await.talk.len();
        assert!(
            day.gh(issue::close_args(&issue(close)))
                .await
                .ends_with("is already closed")
        );
        assert_eq!(day.item("acme/shop", 478).await.talk.len(), said);
        let reopen = asked(json!({ "repo": "acme/shop", "number": 478 }));
        assert_eq!(day.gh(issue::reopen_args(&reopen)).await, "");
        assert!(
            day.gh(issue::reopen_args(&reopen))
                .await
                .ends_with("is already open")
        );
        let merge = |v: Value| -> Vec<String> { pr::merge_args(&asked(v)) };
        let merged = json!({ "repo": "acme/shop", "number": 475, "method": "squash" });
        assert!(
            day.gh(merge(merged))
                .await
                .ends_with("#475 was already merged")
        );
        // Not ready, behind a push, and one that never went in.
        let r = json!({ "repo": "acme/shop", "number": 482, "method": "squash" });
        assert!(day.refused(merge(r)).await.contains("is not mergeable"));
        let r = json!({ "repo": "acme/shop", "number": 482, "method": "squash", "head_sha": "0000000" });
        assert!(
            day.refused(merge(r))
                .await
                .contains("Head branch was modified")
        );
        let r = asked(json!({ "repo": "acme/shop", "number": 482 }));
        assert!(
            day.refused(writes::revert_args(&r))
                .await
                .contains("has not been merged")
        );
    }

    /// The iii app keeps a picture under the login it names: the bytes that
    /// another one may see are not answered to it.
    #[tokio::test]
    async fn a_picture_is_answered_to_the_login_it_is_for() {
        let day = Day::new().await;
        let shot = media::address("https://github.com/user-attachments/assets/1").unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(500, 900)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        // As if ana had fetched it.
        std::fs::create_dir_all(&day.cfg.media.path).unwrap();
        let name = media::name("ana", &shot, std::time::SystemTime::now());
        let file = PathBuf::from(&day.cfg.media.path).join(name);
        std::fs::write(file, png.get_ref()).unwrap();
        let ask = |login: Option<&str>, width: Option<u32>| {
            let r = json!({ "repo": "acme/shop", "number": 482, "url": shot.as_str(), "login": login, "width": width, "length": 1 });
            let cfg = &day.cfg;
            async move { media::media(cfg, &asked(r)).await }
        };
        for (login, width) in [(None, None), (Some("ana"), None), (Some("Ana"), Some(100))] {
            let got = ask(login, width).await.unwrap();
            assert_eq!((got.width, got.height), (Some(500), Some(900)));
        }
        let code = |got: Result<media::MediaResponse, _>| match got {
            Err(iii_sdk::errors::Error::Remote { code, .. }) => code,
            other => panic!("{other:?}"),
        };
        assert_eq!(code(ask(Some("leo"), None).await), "account_changed");
        assert_eq!(code(ask(Some(""), Some(384)).await), "account_changed");
        // gh signs in as somebody else, and the app does not know it yet.
        let state = day.state.with_file_name("leo.json");
        day.change(|s| s["login"] = json!("leo"));
        std::fs::rename(&day.state, &state).unwrap();
        let mut cfg = day.cfg.clone();
        cfg.token = state.to_str().unwrap().into();
        let r = json!({ "repo": "acme/shop", "number": 482, "url": shot.as_str(), "login": "ana", "width": 100 });
        assert_eq!(code(media::media(&cfg, &asked(r)).await), "account_changed");
    }

    /// The commits and the artifacts are read at the same time.
    #[tokio::test]
    async fn the_artifacts_say_what_is_not_there_and_how_large_what_is_here_is() {
        let day = Day::new().await;
        let list = async |number: u64| {
            let r = json!({ "repo": "acme/shop", "number": number, "fresh": true });
            artifacts::artifacts(&day.cfg, &asked(r)).await
        };
        let got = list(482).await.unwrap();
        assert_eq!(
            (got.viewer.login.as_str(), got.host.as_str()),
            ("ana", "github.com")
        );
        let shot = got.artifacts.iter().flat_map(|a| &a.media).next().unwrap();
        assert_eq!((shot.width, shot.height), (None, None));
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(500, 900)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        std::fs::create_dir_all(&day.cfg.media.path).unwrap();
        let url = media::address(&shot.url).unwrap();
        let name = media::name("ana", &url, std::time::SystemTime::now());
        std::fs::write(PathBuf::from(&day.cfg.media.path).join(name), png.get_ref()).unwrap();
        // Also of an answer that was kept from before.
        let r = json!({ "repo": "acme/shop", "number": 482 });
        let got = artifacts::artifacts(&day.cfg, &asked(r)).await.unwrap();
        let again = got.artifacts.iter().flat_map(|a| &a.media);
        let sides: Vec<_> = again
            .filter(|m| m.url == shot.url)
            .map(|m| (m.width, m.height))
            .collect();
        assert_eq!(sides[0], (Some(500), Some(900)));
        // GitHub says 404 to both of these, and they are not the same.
        match list(9999).await {
            Err(iii_sdk::errors::Error::Remote { code, message, .. }) => {
                assert_eq!(
                    (code.as_str(), message.as_str()),
                    (
                        "not_found",
                        "Could not resolve to a PullRequest with the number of 9999."
                    )
                );
            }
            other => panic!("{other:?}"),
        }
        day.change(|s| s["no_artifacts"] = json!(true));
        forget();
        let got = list(482).await.unwrap();
        assert!(!got.available && got.why.is_some() && got.artifacts.is_empty());
        assert!(!got.head_sha.is_empty());
    }

    #[tokio::test]
    async fn linked_items_answer_together() {
        let mut day = Day::new().await;
        let of = |kind: &str, host: &str, scope: &str, key: &str| json!({ "id": format!("{scope}#{key}"), "kind": kind, "host": host, "scope": scope, "key": key });
        let ask = |items: Vec<Value>| asked::<linked::LinkedRequest>(json!({ "items": items }));
        // Those that go to GitHub: gh says whose token it has by itself.
        let calls = |day: &Day| {
            let state = std::fs::read_to_string(&day.state).unwrap();
            let state: Value = serde_json::from_str(&state).unwrap();
            let calls = state["calls"].as_array().unwrap();
            calls.iter().filter(|call| call[0] != "auth").count()
        };
        let shop = |kind, key| of(kind, "github.com", "acme/shop", key);
        let items = vec![
            shop("pull_request", "482"),
            shop("issue", "478"),
            // A pull request at the address of an issue.
            shop("issue", "475"),
            shop("issue", "9999"),
            of("issue", "github.com", "acme/gone", "1"),
            of("issue", "github.com", "acme/shop\") { id } }", "1"),
            shop("discussion", "3"),
            shop("issue", "#478"),
        ];
        let got = linked::read(&day.cfg, &ask(items.clone())).await.unwrap();
        let got = serde_json::to_value(got).unwrap();
        let items_read = got["items"].as_array().unwrap();
        let ids: Vec<_> = items_read.iter().map(|i| &i["id"]).collect();
        assert_eq!(ids, ["acme/shop#482", "acme/shop#478", "acme/shop#475"]);
        assert_eq!(
            got["items"][0]["checks"],
            json!({ "total": 5, "passed": 4, "failed": 1, "running": 0 })
        );
        assert_eq!(got["items"][1]["state"], json!({ "category": "open" }));
        assert!(got["items"][1].get("checks").is_none());
        assert_eq!(got["items"][2]["state"], json!({ "category": "merged" }));
        // What is gone is in no list, what could not be asked for has its reason.
        assert_eq!(got["unread"], json!([]));
        let reasons: Vec<_> = got["refused"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (&r["id"], &r["reason"]))
            .collect();
        assert_eq!(
            json!(reasons),
            json!([
                ["acme/shop\") { id } }#1", "invalid_scope"],
                ["acme/shop#3", "invalid_kind"],
                ["acme/shop##478", "invalid_key"],
            ])
        );
        // In none, which is said. One that isn't known has no `stack` at all.
        assert_eq!(got["items"][0].get("stack"), Some(&json!(null)));
        assert_eq!(got["items"][1].get("stack"), Some(&json!(null)));
        assert_eq!(calls(&day), 3, "the host, all of them, and who builds on");
        // Of another host nothing is asked, and its own is remembered.
        let other = of("issue", "ghe.example.com", "acme/shop", "478");
        let got = linked::read(&day.cfg, &ask(vec![other.clone()])).await;
        let got = got.unwrap();
        assert!(got.items.is_empty());
        assert_eq!(got.refused[0].reason, linked::LinkedReason::OtherHost);
        assert_eq!(calls(&day), 3);
        let both = ask(vec![other, shop("issue", "478")]);
        let got = linked::read(&day.cfg, &both).await.unwrap();
        assert_eq!(got.items.len(), 1);
        assert_eq!(calls(&day), 4);
        // Twenty with each query, in the order they were asked for.
        let many: Vec<_> = (0..45)
            .map(|n| {
                let mut one = shop("issue", "478");
                one["id"] = json!(n.to_string());
                one
            })
            .collect();
        let got = linked::read(&day.cfg, &ask(many)).await.unwrap();
        let ids: Vec<u32> = got.items.iter().map(|i| i.id.parse().unwrap()).collect();
        assert_eq!(ids, Vec::from_iter(0..45));
        assert_eq!(calls(&day), 7);
        // Too many, and nobody signed in.
        let many = ask(vec![shop("issue", "478"); 51]);
        assert!(linked::read(&day.cfg, &many).await.is_err());
        day.cfg.token = "nobody".into();
        match linked::read(&day.cfg, &ask(items)).await.unwrap_err() {
            Error::Remote { code, .. } => assert_eq!(code, "not_signed_in"),
            other => panic!("{other}"),
        }
    }

    #[tokio::test]
    async fn a_branch_finds_its_pull_requests_and_their_stack() {
        let day = Day::new().await;
        let find = async |host: &str, scope: &str, branch: &str| {
            let r = asked(json!({ "host": host, "scope": scope, "branch": branch }));
            found::find(&day.cfg, &r).await
        };
        let shop = async |branch: &str| {
            let got = find("github.com", "acme/shop", branch).await.unwrap();
            serde_json::to_value(got).unwrap()["items"].take()
        };
        let base = |number: u64, base: &str| {
            day.change(|s| {
                let items = s["items"].as_array_mut().unwrap();
                let it = items.iter_mut().find(|i| i["number"] == number);
                it.unwrap()["base"] = json!(base);
            })
        };
        let got = shop("warehouse-backoff").await;
        assert_eq!(got.as_array().unwrap().len(), 1);
        assert_eq!(got[0]["url"], "https://github.com/acme/shop/pull/482");
        assert_eq!(got[0]["checks"]["failed"], 1);
        assert_eq!(got[0].get("stack"), Some(&json!(null)));
        assert!(got[0]["head"].is_string());
        let merged = shop("leo/475").await;
        assert_eq!(merged[0]["state"]["category"], "merged");
        assert!(merged[0]["head"].is_string());
        for branch in ["main", "nobody/1"] {
            assert_eq!(shop(branch).await, json!([]), "{branch}");
        }
        // One on it, and one on that one.
        base(481, "warehouse-backoff");
        base(477, "leo/481");
        for (branch, position) in [("warehouse-backoff", 1), ("leo/481", 2), ("mira/477", 3)] {
            let wants = json!({ "id": "acme/shop#482", "size": 3, "position": position });
            assert_eq!(shop(branch).await[0]["stack"], wants, "{branch}");
        }
        // Two on one are no line.
        base(477, "warehouse-backoff");
        assert!(shop("leo/481").await[0].get("stack").is_none());
        // The search takes this one for one into `main`, and leaves it out.
        base(477, "main-next");
        assert!(shop("leo/481").await[0].get("stack").is_none());
        // Elsewhere there is nothing to say, and of one that is gone no answer.
        let got = find("ghe.example.com", "acme/shop", "leo/481").await;
        assert!(got.unwrap().items.is_empty());
        let got = find("gitlab.com", "acme/tools/shop", "leo/481").await;
        assert!(got.unwrap().items.is_empty());
        for (scope, branch, wants) in [
            ("acme/gone", "x", "not_found"),
            ("acme", "x", "invalid_scope"),
            ("https://github.com/acme/shop", "x", "invalid_scope"),
            ("acme/shop", "a..b", "invalid_branch"),
            ("acme/shop", "refs/heads/leo/481", "invalid_branch"),
        ] {
            match find("github.com", scope, branch).await.unwrap_err() {
                Error::Remote { code, .. } => assert_eq!(code, wants, "{scope} {branch}"),
                other => panic!("{other}"),
            }
        }
    }

    #[tokio::test]
    async fn a_page_of_an_artifact_comes_in_parts() {
        let day = Day::new().await;
        let r =
            json!({ "repo": "acme/shop", "number": 482, "artifact": 2, "offset": 0, "length": 15 });
        let got = media::media(&day.cfg, &asked(r)).await.unwrap();
        assert_eq!(
            (got.data.as_str(), got.mime.as_str()),
            ("PCFkb2N0eXBlIGh0bWw+", "text/html")
        );
        // A text is not a page.
        let r = json!({ "repo": "acme/shop", "number": 482, "artifact": 1 });
        assert!(media::media(&day.cfg, &asked(r)).await.is_err());
        let r = json!({ "repo": "acme/shop", "number": 482, "url": "https://evil.test/a.png" });
        assert!(media::media(&day.cfg, &asked(r)).await.is_err());
    }
}
