//! Deterministic relevance tests for `reflex::discover` over a frozen
//! snapshot of the live catalog (509 functions with their real
//! descriptions and request schemas, captured 2026-08-28 via
//! `engine::functions::info`; descriptions refreshed 2026-09-03 from the
//! repo-wide description lint, MOT-4680; the approval, compose, context,
//! browser::act, database::history, directory, fp, gantry, publish, state,
//! workflow and worktree entries re-captured 2026-10-29 from the observe v2
//! registrations; gantry's type-registration hook and the retired
//! `eval::start` have no current registration and left the snapshot; on
//! 2026-10-30 every description the observe v2 port changed was re-read
//! from its registration (the agent `run` / `start` functions of claude,
//! codex, cursor, devin, grok, hermes, opencode and pi, a2ui::binding::set,
//! browser::cookies::list / set, shell::exec_bg and
//! directory::system-prompts::delete), and `cron::on-config-change`, which
//! the port retired, left the snapshot; shell::exec got `follow_worktree`
//! on 2026-11-24). bm25 — the shipped
//! default — is purely lexical, so no engine, no model, and no judge are
//! involved: expectations pin exact function sets and run in
//! milliseconds. If a rank change breaks one of these, either the scorer
//! regressed or the expectation needs a *reviewed* update — never loosen
//! an assertion to make a run green without reading the new result.

use std::sync::Arc;

use serde_json::Value;
use tokio::sync::RwLock;

use crate::config::SkillsConfig;
use crate::functions::registry::RegistryCache;
use crate::functions::search::{
    Deps, SearchFunctionsRequest, SearchFunctionsResponse, search_functions,
};
use crate::functions::search_index::ToolSchema;

const CATALOG_FIXTURE: &str = include_str!("../../tests/fixtures/discover_catalog.json");

fn fixture_catalog() -> Vec<ToolSchema> {
    let entries: Vec<Value> = serde_json::from_str(CATALOG_FIXTURE).expect("fixture parses");
    let catalog: Vec<ToolSchema> = entries
        .iter()
        .map(|entry| ToolSchema {
            name: entry["name"].as_str().expect("fixture name").to_string(),
            description: entry["description"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            parameters: entry["parameters"].clone(),
            namespaces: Vec::new(),
        })
        .collect();
    assert_eq!(catalog.len(), 509, "fixture catalog count changed");
    catalog
}

#[test]
fn system_prompt_write_catalog_keeps_full_discovery_guidance() {
    let catalog = fixture_catalog();
    for (id, expected) in [
        (
            "directory::system-prompts::create",
            "Create a NEW system prompt at <skills_folder>/system-prompts/<name>.md from full-file markdown content (frontmatter block included; a non-empty `description` is required, and a declared frontmatter `name` must match the requested name). Rejects names that already exist anywhere in the merged system-prompt scan, or a target path that already exists on disk (even one the scanner would skip). The write is atomic and fans out directory::system-prompts::on-change with { op: \"create\" }. Use directory::system-prompts::update to edit existing system prompts.",
        ),
        (
            "directory::system-prompts::update",
            "Overwrite one EXISTING filesystem-backed system prompt with new full-file markdown content. Updating a worker-bundled prompt (`builtin: true` in the list) that has no local file yet copy-on-writes that file, which then shadows the bundled copy. The frontmatter must keep a non-empty `description` (and a valid `name` when it declares one) — the same rules the scanner enforces, so an update can never produce a file the next directory::system-prompts::list would skip. The write is atomic and fans out directory::system-prompts::on-change with { op: \"update\" }. Returns the system prompt's effective name after the write (frontmatter `name:` wins over the file stem).",
        ),
        (
            "directory::system-prompts::delete",
            "Permanently delete one EXISTING filesystem-backed system prompt by name. Resolves against the same merged scan as directory::system-prompts::list, removes only that prompt's markdown file, and calls directory::system-prompts::on-change with { op: \"delete\" }.",
        ),
    ] {
        let description = catalog
            .iter()
            .find(|entry| entry.name == id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .description
            .as_str();
        assert_eq!(description, expected, "stale discovery guidance for {id}");
    }
}

fn fixture_deps() -> Deps {
    let config = SkillsConfig {
        registry_search: false,
        ..SkillsConfig::default()
    };
    Deps {
        config: config.into_shared(),
        catalog: Arc::new(RwLock::new(Arc::new(fixture_catalog()))),
        sessions: Arc::default(),
        registry_cache: RegistryCache::new(std::time::Duration::from_millis(0)),
        semantic: super::search_semantic::SemanticSearch::default(),
        judge: super::search_judge::JudgeSearch::default(),
        registered_workers: None,
        iii: None,
    }
}

async fn ask_capabilities(deps: &Deps, capabilities: &[&str]) -> SearchFunctionsResponse {
    search_functions(
        deps,
        SearchFunctionsRequest {
            namespace: None,
            capabilities: capabilities.iter().map(|value| (*value).into()).collect(),
        },
    )
    .await
    .expect("search succeeds")
}

async fn ask(deps: &Deps, capability: &str) -> SearchFunctionsResponse {
    ask_capabilities(deps, &[capability]).await
}

fn workers(response: &SearchFunctionsResponse) -> Vec<&str> {
    response
        .workers
        .iter()
        .map(|worker| worker.worker.as_str())
        .collect()
}

fn function_ids(response: &SearchFunctionsResponse) -> Vec<&str> {
    response
        .workers
        .iter()
        .flat_map(|worker| worker.functions.iter().map(|f| f.function_id.as_str()))
        .collect()
}

#[tokio::test]
async fn state_persistence_query_returns_set_and_get() {
    let deps = fixture_deps();
    let response = ask(
        &deps,
        "store a value under a key in the state scope and read it back",
    )
    .await;
    let ids = function_ids(&response);
    assert_eq!(workers(&response)[0], "state", "ids: {ids:?}");
    assert!(ids.contains(&"state::set"), "ids: {ids:?}");
    assert!(ids.contains(&"state::get"), "ids: {ids:?}");
}

#[tokio::test]
async fn shell_command_query_returns_exec() {
    let deps = fixture_deps();
    let response = ask(&deps, "run a shell command on this machine").await;
    let ids = function_ids(&response);
    assert_eq!(workers(&response)[0], "shell", "ids: {ids:?}");
    assert!(ids.contains(&"shell::exec"), "ids: {ids:?}");
}

#[tokio::test]
async fn github_repository_query_returns_repo_view() {
    let deps = fixture_deps();
    let response = ask(&deps, "check the stargazers count of a github repository").await;
    let ids = function_ids(&response);
    assert_eq!(workers(&response)[0], "github", "ids: {ids:?}");
    // "stargazers" appears in no request contract (it is response-shape
    // vocabulary), so finding the repo via search or viewing it are both
    // correct lexical resolutions.
    assert!(
        ids.contains(&"github::repo::view") || ids.contains(&"github::search::repos"),
        "ids: {ids:?}"
    );
}

#[tokio::test]
async fn issue_comment_query_returns_issue_comment() {
    let deps = fixture_deps();
    let response = ask(&deps, "comment on an open github issue").await;
    let ids = function_ids(&response);
    assert!(ids.contains(&"github::issue::comment"), "ids: {ids:?}");
}

#[tokio::test]
async fn web_page_query_returns_web_fetch() {
    let deps = fixture_deps();
    let response = ask(&deps, "fetch the content of a web page by url").await;
    let ids = function_ids(&response);
    assert!(ids.contains(&"web::fetch"), "ids: {ids:?}");
}

#[tokio::test]
async fn python_code_query_returns_code_runner_run() {
    let deps = fixture_deps();
    let response = ask(&deps, "execute a snippet of python code").await;
    let ids = function_ids(&response);
    assert!(ids.contains(&"code-runner::run"), "ids: {ids:?}");
}

#[tokio::test]
async fn storage_upload_query_returns_put_object() {
    let deps = fixture_deps();
    let response = ask(&deps, "upload an object into the storage bucket").await;
    let ids = function_ids(&response);
    assert!(ids.contains(&"storage::putObject"), "ids: {ids:?}");
}

#[tokio::test]
async fn database_schema_query_returns_describe_functions() {
    let deps = fixture_deps();
    let response = ask(&deps, "describe the database schema and its tables").await;
    let ids = function_ids(&response);
    assert_eq!(workers(&response)[0], "database", "ids: {ids:?}");
    assert!(
        ids.contains(&"database::describeSchema") || ids.contains(&"database::describeTable"),
        "ids: {ids:?}"
    );
}

#[tokio::test]
async fn screenshot_query_returns_browser_screenshot() {
    let deps = fixture_deps();
    let response = ask(&deps, "take a screenshot of the current page").await;
    let ids = function_ids(&response);
    assert!(ids.contains(&"browser::screenshot"), "ids: {ids:?}");
}

/// The control plane's ways to find and to stop what a person names, with the descriptions it registers.
fn with_control_plane() -> Vec<ToolSchema> {
    let source = include_str!("../../../control-plane/src/functions.rs");
    let text: String = source.split("\\\n").map(str::trim_start).collect();
    let described = |name: &str| {
        let start = format!("const {name}: &str = \"");
        let rest = &text[text.find(&start).expect(name) + start.len()..];
        rest[..rest.find("\";").expect(name)].to_string()
    };
    let tool = |id: &str, description: &str, parameters: &[&str]| ToolSchema {
        name: format!("control-plane::{id}"),
        description: described(description),
        parameters: serde_json::json!({ "type": "object", "properties": parameters.iter()
            .map(|name| (name.to_string(), serde_json::json!({})))
            .collect::<serde_json::Map<_, _>>() }),
        namespaces: Vec::new(),
    };
    let mut catalog = fixture_catalog();
    catalog.extend([
        tool(
            "activities::list",
            "FIND_DESC",
            &["filter", "order", "cursor", "limit"],
        ),
        tool(
            "activities::graph",
            "GRAPH_DESC",
            &["activity_id", "root_id", "project_id", "depth", "relations"],
        ),
        tool(
            "commands::preview",
            "PREVIEW_DESC",
            &["action", "target", "include_shared", "args"],
        ),
        tool(
            "commands::execute",
            "EXECUTE_DESC",
            &["preview_id", "idempotency_key"],
        ),
    ]);
    catalog
}

/// D-190: an agent asked to stop a conversation by its name searched for these two, got nothing of the
/// control plane, and asked the person's approval for `session::list` and `harness::stop`.
#[tokio::test]
async fn finding_and_stopping_a_conversation_leads_to_the_control_plane() {
    let deps = Deps {
        catalog: Arc::new(RwLock::new(Arc::new(with_control_plane()))),
        ..fixture_deps()
    };
    for (asked, first) in [
        (
            &[
                "stop or abort a running chat session",
                "list chat sessions by name",
            ][..],
            &[
                "control-plane::commands::preview",
                "control-plane::activities::list",
            ][..],
        ),
        (
            &["find a chat session by name"],
            &["control-plane::activities::list"],
        ),
        (
            &["find an agent or a job by its name"],
            &["control-plane::activities::list"],
        ),
        (
            &["what a chat session is doing now"],
            &["control-plane::activities::graph"],
        ),
        (
            &["see what an agent is doing"],
            &["control-plane::activities::graph"],
        ),
        (&["stop an agent"], &["control-plane::commands::preview"]),
        (&["stop a job"], &["control-plane::commands::preview"]),
    ] {
        let response = ask_capabilities(&deps, asked).await;
        let ids = function_ids(&response);
        assert_eq!(workers(&response)[0], "control-plane", "{asked:?}: {ids:?}");
        for id in first {
            assert!(ids.contains(id), "{asked:?}: {ids:?}");
        }
    }
    // What is asked about something else is not taken over.
    let response = ask(&deps, "stop the browser recording").await;
    assert_eq!(workers(&response)[0], "browser");
}

#[tokio::test]
async fn gibberish_query_returns_refine_guidance() {
    let deps = fixture_deps();
    let response = ask(&deps, "zzzz qqqq wwww").await;
    assert!(response.workers.is_empty());
    assert!(
        response.guidance.contains("No functions matched"),
        "guidance: {}",
        response.guidance
    );
    assert!(response.guidance.contains("next decision point"));
    assert!(
        response
            .guidance
            .contains("all unmet external capabilities")
    );
    assert!(
        response.guidance.contains(
            "Do not search for intrinsic reasoning, summarization, planning, or formatting"
        )
    );
    assert!(
        response
            .guidance
            .contains("do not repeat needs already represented")
    );
}

#[tokio::test]
async fn engine_and_the_search_itself_never_appear_in_results() {
    let deps = fixture_deps();
    for query in [
        "list every available function on the engine",
        "enqueue a message onto a queue topic",
        "route my objective to the right worker",
    ] {
        let response = ask(&deps, query).await;
        for id in function_ids(&response) {
            assert!(
                !id.starts_with("engine::") && id != crate::functions::search_index::SEARCH_FN,
                "query {query:?} leaked {id}"
            );
        }
    }
}

#[tokio::test]
async fn results_respect_worker_and_function_caps() {
    let deps = fixture_deps();
    let response = ask(
        &deps,
        "read write delete list get set update files values objects",
    )
    .await;
    assert!(
        response.workers.len() <= 6,
        "workers: {:?}",
        workers(&response)
    );
    assert!(function_ids(&response).len() <= 12);
}

#[tokio::test]
async fn clear_leader_queries_do_not_drag_config_handlers() {
    let deps = fixture_deps();
    let response = ask(&deps, "check the stargazers count of a github repository").await;
    for id in function_ids(&response) {
        assert!(
            !id.ends_with("on-config-change"),
            "config handler rode along: {id}"
        );
    }
}

#[tokio::test]
async fn same_query_is_deterministic_across_fresh_deps() {
    let first = ask(
        &fixture_deps(),
        "persist a value under a key and read it back later",
    )
    .await;
    let second = ask(
        &fixture_deps(),
        "persist a value under a key and read it back later",
    )
    .await;
    assert_eq!(
        serde_json::to_value(&first.workers).unwrap(),
        serde_json::to_value(&second.workers).unwrap()
    );
}

#[tokio::test]
async fn repeat_query_in_one_session_omits_delivered_contracts() {
    use opentelemetry::baggage::BaggageExt;
    use opentelemetry::{Context, KeyValue};
    let deps = fixture_deps();
    let context =
        Context::current_with_baggage(vec![KeyValue::new("iii.session.id", "relevance-session")]);
    let _guard = context.attach();
    let first = ask(&deps, "persist a value under a key and read it back later").await;
    let first_ids: Vec<&str> = function_ids(&first);
    assert!(first_ids.contains(&"state::set"));
    // A different request overlapping the first: overlapping contracts are
    // omitted and named in the guidance instead. ("update persisted value"
    // used to overlap through the old "Set a value in state" wording; the
    // linted descriptions rank state::update alone for it.)
    let second = ask_capabilities(&deps, &["store a value at a key", "list state keys"]).await;
    for id in function_ids(&second) {
        assert!(
            !first_ids.contains(&id),
            "repeat query re-sent an already delivered contract: {id}"
        );
    }
    assert!(
        second
            .guidance
            .contains("Already provided earlier in this session"),
        "guidance: {}",
        second.guidance
    );
    // An IDENTICAL query selects only already-delivered ids: the all-repeat
    // path re-sends the full contracts (compaction recovery), no omission.
    let third = ask(&deps, "persist a value under a key and read it back later").await;
    assert!(
        function_ids(&third).contains(&"state::set"),
        "all-repeat query must re-send full contracts: {:?}",
        function_ids(&third)
    );
    assert!(
        !third
            .guidance
            .contains("Already provided earlier in this session")
    );
}

#[tokio::test]
async fn guidance_hands_selected_candidates_to_batched_function_info() {
    let deps = fixture_deps();
    let response = ask(&deps, "run a shell command on this machine").await;
    assert!(response.guidance.contains("candidates"));
    assert!(response.guidance.contains("engine::functions::info"));
    assert!(response.guidance.contains("function_ids"));
    assert!(response.guidance.contains("smallest candidate set"));
    assert!(
        response
            .guidance
            .contains("all unmet external capabilities")
    );
    assert!(!response.guidance.contains("listed request fields"));
    assert!(
        response
            .guidance
            .contains("directory::search_functions again")
    );
}

#[tokio::test]
#[ignore = "exploratory dump for precision tuning"]
async fn dump_probe_queries() {
    use crate::functions::search_index::{Bm25Index, canonical_tools};
    let corpus = canonical_tools(&fixture_catalog());
    let index = Bm25Index::build(&corpus);
    for query in [
        "persist a value under a key and read it back later",
        "check the stargazers count of a github repository",
        "close a github issue",
        "kill a running process by pid",
        "list the files in a folder on the filesystem",
        "get the value",
        "send a message to a stream group",
        "read the browser console logs",
        "merge a pull request after checks pass",
        "create a new pull request",
    ] {
        let ranked = index.rank_with_matches(query);
        let leader = ranked.first().map(|(_, s, _)| *s).unwrap_or(0.0);
        let rows: Vec<String> = ranked
            .iter()
            .take(10)
            .map(|(id, s, m)| format!("{id}={:.0}%/m{m}", s / leader * 100.0))
            .collect();
        println!("Q: {query}\n   {rows:?}\n");
    }
    let deps = fixture_deps();
    for query in [
        "kill a running process by pid",
        "list the files in a directory",
        "close a github issue",
        "create a new pull request",
        "delete a stored value",
        "send a message to a stream group",
        "schedule a recurring job",
        "search for a text pattern in files",
        "start and stop a managed worker",
        "presign a temporary download url",
        "count the tokens in the context window",
        "get the value",
        "read the browser console logs",
        "merge a pull request after checks pass",
        "compare and set a state key atomically",
    ] {
        let response = ask(&deps, query).await;
        let ids = function_ids(&response);
        println!("Q: {query}\n   -> {} fns: {ids:?}\n", ids.len());
    }
}

// ---- precision battery: sharp queries must not drag whole families or
// ---- cross-worker tails. Added while tuning the scorer (camelCase split +
// ---- name-token boost + function floor); these pin the *desired* shape.

#[tokio::test]
async fn presign_url_query_finds_the_camel_cased_function() {
    let deps = fixture_deps();
    let response = ask(&deps, "presign a temporary download url").await;
    let ids = function_ids(&response);
    assert!(ids.contains(&"storage::presignUrl"), "ids: {ids:?}");
}

#[tokio::test]
async fn file_listing_query_returns_filesystem_listers_not_registries() {
    let deps = fixture_deps();
    // "directory" collides with the literal `directory` worker, which no
    // lexical scorer can untangle — real fs-listing intents phrase it as
    // folder/filesystem, which is what this pins.
    let response = ask(&deps, "list the files in a folder on the filesystem").await;
    let ids = function_ids(&response);
    assert!(
        ids.iter()
            .any(|id| id.ends_with("fs::ls") || id.ends_with("list-folder")),
        "no filesystem lister in: {ids:?}"
    );
    assert!(!ids.contains(&"state::list_keys"), "ids: {ids:?}");
}

#[tokio::test]
async fn close_issue_query_prunes_the_issue_family() {
    let deps = fixture_deps();
    let response = ask(&deps, "close a github issue").await;
    let ids = function_ids(&response);
    assert_eq!(ids.first(), Some(&"github::issue::close"), "ids: {ids:?}");
    assert!(!ids.contains(&"github::issue::create"), "ids: {ids:?}");
    assert!(!ids.contains(&"github::issue::list"), "ids: {ids:?}");
    assert!(ids.len() <= 4, "family rode along: {ids:?}");
}

#[tokio::test]
async fn create_pr_query_stays_within_github() {
    let deps = fixture_deps();
    let response = ask(&deps, "create a new pull request").await;
    let ids = function_ids(&response);
    assert_eq!(ids.first(), Some(&"github::pr::create"), "ids: {ids:?}");
    assert!(
        !ids.iter().any(|id| id.starts_with("directory::")),
        "directory rode along: {ids:?}"
    );
}

#[tokio::test]
async fn merge_pr_query_keeps_merge_and_checks() {
    let deps = fixture_deps();
    let response = ask(&deps, "merge a pull request after checks pass").await;
    let ids = function_ids(&response);
    assert!(ids.contains(&"github::pr::merge"), "ids: {ids:?}");
    assert!(ids.contains(&"github::pr::checks"), "ids: {ids:?}");
    assert!(!ids.contains(&"github::pr::create"), "ids: {ids:?}");
    assert!(ids.len() <= 6, "family rode along: {ids:?}");
}

#[tokio::test]
async fn console_logs_query_stays_tight() {
    let deps = fixture_deps();
    let response = ask(&deps, "read the browser console logs").await;
    let ids = function_ids(&response);
    assert_eq!(ids.first(), Some(&"browser::console::read"), "ids: {ids:?}");
    assert!(!ids.contains(&"browser::sessions::start"), "ids: {ids:?}");
    assert!(!ids.contains(&"browser::sessions::attach"), "ids: {ids:?}");
    assert!(ids.len() <= 6, "family rode along: {ids:?}");
}

#[tokio::test]
async fn generic_get_value_returns_getters_not_the_fp_family() {
    let deps = fixture_deps();
    let response = ask(&deps, "get the value").await;
    let ids = function_ids(&response);
    assert!(ids.contains(&"state::get"), "ids: {ids:?}");
    for tail in ["fp::drop", "fp::take", "fp::when", "fp::sortBy", "fp::nth"] {
        assert!(!ids.contains(&tail), "fp tail rode along: {ids:?}");
    }
}

#[tokio::test]
async fn stream_message_query_prefers_the_available_sender() {
    let deps = fixture_deps();
    let response = ask(&deps, "send a message to a stream group").await;
    let ids = function_ids(&response);
    // `stream` is an engine builtin and is intentionally absent from the
    // public function catalog. Pin the best callable sender in the fixture.
    assert_eq!(ids.first(), Some(&"hermes::send"), "ids: {ids:?}");
    assert!(
        !ids.contains(&"iii::queue::redrive_message"),
        "ids: {ids:?}"
    );
}

#[tokio::test]
async fn kill_process_query_skips_the_status_tail() {
    let deps = fixture_deps();
    let response = ask(&deps, "kill a running process by pid").await;
    let ids = function_ids(&response);
    assert_eq!(ids.first(), Some(&"shell::kill"), "ids: {ids:?}");
    // worker::status legitimately covers process/pid vocabulary the kill
    // contract lacks ("job"); pure lexical ranking cannot exclude it, so
    // pin the tail to that single semi-relevant survivor.
    assert!(ids.len() <= 2, "ids: {ids:?}");
}

#[tokio::test]
async fn compare_and_set_query_puts_the_atomic_function_first() {
    let deps = fixture_deps();
    let response = ask(&deps, "compare and set a state key atomically").await;
    let ids = function_ids(&response);
    assert_eq!(ids.first(), Some(&"state::compare-and-set"), "ids: {ids:?}");
    assert!(ids.len() <= 6, "family rode along: {ids:?}");
}

#[tokio::test]
async fn multiple_capabilities_return_every_need_in_one_call() {
    let deps = fixture_deps();
    let response = ask_capabilities(
        &deps,
        &[
            "register javascript functions on the engine bus",
            "read and write persistent state values",
            "take a screenshot of the page",
        ],
    )
    .await;
    let ids = function_ids(&response);
    assert!(
        ids.contains(&"code-runner::register_function"),
        "ids: {ids:?}"
    );
    assert!(ids.contains(&"state::set"), "ids: {ids:?}");
    assert!(ids.contains(&"state::get"), "ids: {ids:?}");
    assert!(ids.contains(&"browser::screenshot"), "ids: {ids:?}");
    assert!(
        response.workers.len() <= 6,
        "workers: {:?}",
        workers(&response)
    );
}

#[tokio::test]
async fn eight_capabilities_keep_per_capability_coverage_across_batches() {
    let deps = fixture_deps();
    let response = ask_capabilities(
        &deps,
        &[
            "register javascript functions on the engine bus",
            "read and write persistent state values",
            "take a screenshot of the page",
            "send an email",
            "run a shell command",
            "create a github pull request",
            // second batch
            "run a sql query against a database",
            "extract the text of a pdf document",
        ],
    )
    .await;
    let ids = function_ids(&response);
    for expected in [
        "code-runner::register_function",
        "state::set",
        "browser::screenshot",
        "github::pr::create",
        "pdf::extract-text",
    ] {
        assert!(
            ids.iter().any(|id| id.starts_with(expected)),
            "missing {expected}; ids: {ids:?}"
        );
    }
    let namespaces = workers(&response);
    for expected in ["email", "shell", "database"] {
        assert!(namespaces.contains(&expected), "workers: {namespaces:?}");
    }
    assert!(
        !response.guidance.contains("were searched"),
        "{}",
        response.guidance
    );
}

#[tokio::test]
async fn todo_app_capabilities_resolve_in_one_call() {
    let deps = fixture_deps();
    let response = ask_capabilities(
        &deps,
        &[
            "register todo CRUD functions on the bus with the code runner",
            "read and write persistent todo state under a scope",
        ],
    )
    .await;
    let ids = function_ids(&response);
    assert!(
        ids.contains(&"code-runner::register_function"),
        "ids: {ids:?}"
    );
    assert!(ids.contains(&"state::set"), "ids: {ids:?}");
    assert!(ids.contains(&"state::get"), "ids: {ids:?}");
}

#[tokio::test]
async fn repeated_empty_searches_stay_empty() {
    use opentelemetry::baggage::BaggageExt;
    use opentelemetry::{Context, KeyValue};
    let deps = fixture_deps();
    let context =
        Context::current_with_baggage(vec![KeyValue::new("iii.session.id", "empty-session")]);
    let _guard = context.attach();
    assert!(ask(&deps, "zzz qqq").await.workers.is_empty());
    assert!(ask(&deps, "xxx yyy").await.workers.is_empty());
    assert!(ask(&deps, "zzz presign qqq").await.workers.is_empty());
}
