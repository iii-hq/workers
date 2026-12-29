use approval_gate::permissions::{Decision, Permissions, parse_rules_from_config};
use approval_gate::types::PermissionMode;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct RepositoryPermissions {
    rules: Vec<Value>,
}

fn repository_permissions() -> Permissions {
    permissions_from_yaml(include_str!("../../iii-permissions.yaml"))
}

fn permissions_from_yaml(source: &str) -> Permissions {
    let config: RepositoryPermissions =
        serde_yaml_ng::from_str(source).expect("repository permissions should be valid YAML");
    let entries = config.rules.len();
    let specs = parse_rules_from_config(&Value::Array(config.rules));
    // The gate reads a list with an entry it cannot read as no list at all.
    assert_eq!(
        specs.len(),
        entries,
        "every repository rule should be readable"
    );
    Permissions::compile(&specs).expect("repository permission rules should compile")
}

#[test]
fn mesh_reads_are_allowed_in_root_and_worker_permissions() {
    for permissions in [
        repository_permissions(),
        permissions_from_yaml(include_str!("../../mesh/iii-permissions.yaml")),
    ] {
        for id in ["mesh::status", "mesh::nodes::list", "mesh::nodes::get"] {
            assert!(
                matches!(
                    permissions.check(id, &json!({}), PermissionMode::Manual),
                    Decision::Allow { .. }
                ),
                "{id} should be allowed"
            );
        }
    }
}

#[test]
fn a_tailscale_whois_that_names_a_capability_waits_for_a_person() {
    for permissions in [
        repository_permissions(),
        permissions_from_yaml(include_str!("../../tailscale/iii-permissions.yaml")),
    ] {
        for mode in [PermissionMode::Manual, PermissionMode::Auto] {
            let check = |args: Value| permissions.check("tailscale::whois", &args, mode);
            for args in [
                json!({ "ip": "100.64.0.9" }),
                json!({ "ip": "100.64.0.9", "capability": null }),
            ] {
                assert!(
                    matches!(check(args.clone()), Decision::Allow { .. }),
                    "{args}"
                );
            }
            for capability in ["example.com/cap/app", ""] {
                let args = json!({ "ip": "100.64.0.9", "capability": capability });
                assert_eq!(check(args.clone()), Decision::NeedsApproval, "{args}");
            }
        }
    }
}

#[test]
fn secret_values_and_writes_are_denied_in_root_and_worker_permissions() {
    for permissions in [
        repository_permissions(),
        permissions_from_yaml(include_str!("../../secrets/iii-permissions.yaml")),
    ] {
        for id in [
            "secrets::resolve",
            "secrets::backend-references",
            "secrets::set",
            "secrets::compare-and-set",
            "secrets::delete",
            "secrets::access",
            "secrets::import",
            "secrets::on-config-change",
            "secrets::on-changed",
        ] {
            assert!(
                matches!(
                    permissions.check(id, &json!({}), PermissionMode::Manual),
                    Decision::Deny { .. }
                ),
                "{id} should be denied"
            );
        }
    }
}

/// With `spend: true` it pays from the person's account: in manual and auto an
/// agent is never one "approve always" away from it. This reads the rule; in
/// full mode the gate allows every function before it looks at any rule.
#[test]
fn a_providers_key_is_checked_by_the_person() {
    for id in ["router::provider::check", "provider::elevenlabs::check"] {
        assert!(
            matches!(
                repository_permissions().check(
                    id,
                    &json!({ "spend": true }),
                    PermissionMode::Manual
                ),
                Decision::Deny { .. }
            ),
            "{id} should be denied"
        );
    }
}

/// The queue worker has its functions under two names. Its own give an agent no
/// more than the engine's names for the same calls, whoever's rules are read.
#[test]
fn the_queues_own_names_give_no_more_than_the_engines() {
    let freedom = |decision: &Decision| match decision {
        Decision::Deny { .. } => 0,
        Decision::NeedsApproval => 1,
        Decision::Allow { .. } => 2,
    };
    let root = repository_permissions();
    let worker = permissions_from_yaml(include_str!("../../queue/iii-permissions.yaml"));
    for mode in [PermissionMode::Manual, PermissionMode::Auto] {
        for (own, engines) in [
            ("queue::publish", "iii::durable::publish"),
            ("queue::redrive", "iii::queue::redrive"),
            ("queue::redrive-message", "iii::queue::redrive_message"),
            ("queue::redrive-messages", "iii::queue::redrive_message"),
            ("queue::discard", "iii::queue::discard_message"),
            ("queue::discard-messages", "iii::queue::discard_message"),
            ("queue::topics", "engine::queue::list_topics"),
            ("queue::overview", "engine::queue::list_topics"),
            ("queue::stats", "engine::queue::topic_stats"),
            ("queue::dead", "engine::queue::dlq_messages"),
            ("queue::find", "engine::queue::dlq_messages"),
        ] {
            let before = root.check(engines, &json!({}), mode);
            for (file, permissions) in [("root", &root), ("queue", &worker)] {
                let now = permissions.check(own, &json!({}), mode);
                assert!(
                    freedom(&now) <= freedom(&before),
                    "{file}, {mode:?}: {own} is {now:?}, {engines} is {before:?}"
                );
            }
        }
        for (file, permissions) in [("root", &root), ("queue", &worker)] {
            let check = |id: &str| permissions.check(id, &json!({}), mode);
            // It calls a listener past its rule. The others are the iii app's
            // plumbing and the worker's own.
            for id in [
                "queue::publish",
                "queue::options",
                "queue::native-ui",
                "queue::on-engine-change",
                "queue::on-config-change",
            ] {
                assert!(
                    matches!(check(id), Decision::Deny { .. }),
                    "{file}, {mode:?}: {id} should be denied"
                );
            }
            // New, with no older name: the person is asked.
            for id in ["queue::waiting", "queue::replace"] {
                assert!(
                    matches!(check(id), Decision::NeedsApproval),
                    "{file}, {mode:?}: {id} should ask"
                );
            }
        }
    }
}

/// iii-cloud (owner decision, 26/11): the agent may do anything but deploy,
/// approve, merge, roll back or write to iii cloud. Those are the page's.
#[test]
fn iii_cloud_deploy_and_writes_are_person_only_in_root_and_worker_permissions() {
    for permissions in [
        repository_permissions(),
        permissions_from_yaml(include_str!("../../iii-cloud/iii-permissions.yaml")),
    ] {
        for id in [
            "iii-cloud::deploy",
            "iii-cloud::promote",
            "iii-cloud::api::write",
            "iii-cloud::secret::provide",
            "iii-cloud::secret::generate",
            "iii-cloud::clone",
            "iii-cloud::folders",
            // How far an agent goes in an environment, and the words it takes for the person's.
            "iii-cloud::handoff",
            "iii-cloud::handoff::reach",
            "iii-cloud::handoff::bind",
            "iii-cloud::handoff::stop",
            "iii-cloud::agent::feed",
            "iii-cloud::agent::send",
            "iii-cloud::agent::answer",
            "iii-cloud::values::save",
            "iii-cloud::values::skip",
            "iii-cloud::problem::skip",
            "iii-cloud::config::import",
            "iii-cloud::override::choose",
            "iii-cloud::promote",
            "iii-cloud::secret::generate",
            "iii-cloud::clone",
            // It lists the folders of the person's home.
            "iii-cloud::folders",
            // What a fix may do with no approval is for the gate to ask, and for the person to renew.
            "iii-cloud::handoff::allows",
            "iii-cloud::handoff::check_again",
        ] {
            assert!(
                matches!(
                    permissions.check(id, &json!({}), PermissionMode::Manual),
                    Decision::Deny { .. }
                ),
                "{id} should be denied"
            );
        }
        // It writes on the person's GitHub: no rule lets it through, and only a fix that the person
        // began on this machine goes without waiting for them (`iii-cloud::handoff::allows`).
        let push = "iii-cloud::handoff::push";
        assert_eq!(
            permissions.check(push, &json!({}), PermissionMode::Manual),
            Decision::NeedsApproval
        );
        for id in [
            "iii-cloud::alerts",
            "iii-cloud::api",
            "iii-cloud::check",
            "iii-cloud::check::get",
            "iii-cloud::check::read",
            "iii-cloud::connect",
            "iii-cloud::handoff::brief",
            "iii-cloud::handoff::progress",
            "iii-cloud::handoff::worktree",
            "iii-cloud::logs::lines",
            "iii-cloud::logs::said",
            "iii-cloud::machine::status",
            "iii-cloud::project::resolve",
            "iii-cloud::project::status",
            "iii-cloud::project::use",
            "iii-cloud::propose",
            "iii-cloud::secret",
            "iii-cloud::site::preview",
            "iii-cloud::values",
            "iii-cloud::version::changes",
            "iii-cloud::version::file",
            "iii-cloud::watch",
            "iii-cloud::status",
            "iii-cloud::handoffs",
            // What an agent does in an environment checks the hand-off itself; `deploy` and `values::save` stay denied.
            "iii-cloud::auto::deploy",
            "iii-cloud::auto::fill",
            "iii-cloud::auto::rollback",
            "iii-cloud::auto::retry",
            "iii-cloud::auto::cancel",
            "iii-cloud::auto::restart",
            "iii-cloud::auto::set",
        ] {
            assert!(
                matches!(
                    permissions.check(id, &json!({}), PermissionMode::Manual),
                    Decision::Allow { .. }
                ),
                "{id} should be allowed"
            );
        }
    }
}

/// The control plane decides who puts a fix live, and refuses the rest: a question on top asks for what the person
/// just asked. Any other answer to what waits is asked about.
#[test]
fn putting_a_ready_fix_live_asks_nothing_here_and_any_other_answer_does() {
    let permissions = repository_permissions();
    let respond = |item: &str, action: &str| {
        let args = json!({ "item_id": item, "action_id": action });
        permissions.check(
            "control-plane::attention::respond",
            &args,
            PermissionMode::Manual,
        )
    };
    // And who reads what was said in a conversation.
    let read = permissions.check(
        "control-plane::activities::transcript",
        &json!({ "activity_id": "a" }),
        PermissionMode::Manual,
    );
    assert!(matches!(read, Decision::Allow { .. }));
    let fix = "control-plane:fix:1a2b";
    assert!(matches!(respond(fix, "deploy"), Decision::Allow { .. }));
    for (item, action) in [
        (fix, "dismiss"),
        (fix, "check_again"),
        ("approval-gate:s1:c1", "approve"),
        ("mail:control-plane:fix:1", "deploy"),
    ] {
        let told = respond(item, action);
        assert!(
            matches!(told, Decision::NeedsApproval),
            "{item} {action}: {told:?}"
        );
    }
}

/// The queue calls any function in its own name, for every worker: the person is asked before an agent's call goes in
/// it. What is only the person's in iii cloud is denied to the agent here, and the worker refuses it from the queue.
#[test]
fn what_an_agent_has_called_later_asks_and_what_is_the_persons_is_denied() {
    for permissions in [
        repository_permissions(),
        permissions_from_yaml(include_str!("../../iii-cloud/iii-permissions.yaml")),
    ] {
        for id in ["iii-cloud::secret::generate", "iii-cloud::clone"] {
            for mode in [PermissionMode::Manual, PermissionMode::Full] {
                let told = permissions.check(id, &json!({}), mode);
                assert!(matches!(told, Decision::Deny { .. }), "{id}: {told:?}");
            }
        }
        for id in [
            "engine::queue::enqueue",
            "iii::queue::redrive",
            "iii::queue::redrive_message",
        ] {
            let told = permissions.check(id, &json!({}), PermissionMode::Manual);
            assert!(matches!(told, Decision::NeedsApproval), "{id}: {told:?}");
        }
    }
}

/// The rules as written, for a call in `namespace`.
fn in_ns(permissions: &Permissions, namespace: &str, id: &str) -> Decision {
    permissions.check_in(Some(namespace), id, &json!({}), PermissionMode::Manual)
}

/// What the gate answers for a call in `namespace` from an agent in `project`.
fn gate(permissions: &Permissions, namespace: &str, id: &str) -> Decision {
    permissions.check_call(
        Some(namespace),
        Some("project"),
        id,
        &json!({}),
        PermissionMode::Manual,
    )
}

#[test]
fn mesh_internal_handlers_are_denied_in_root_and_worker_permissions() {
    for permissions in [
        repository_permissions(),
        permissions_from_yaml(include_str!("../../mesh/iii-permissions.yaml")),
    ] {
        for id in [
            "mesh::auth",
            "mesh::middleware",
            "mesh::on-observer-registration",
            "mesh::on-node-changed",
            "mesh::on-config-change",
            "mesh::ui-content",
            "mesh::configuration-id",
            "mesh-node::status",
            "mesh-node::update",
            "mesh-node::workers::apply",
            "mesh-node::drives::apply",
        ] {
            assert!(
                matches!(
                    permissions.check(id, &json!({}), PermissionMode::Manual),
                    Decision::Deny { .. }
                ),
                "{id} should be denied"
            );
            for namespace in ["laptop", "hub"] {
                assert!(
                    matches!(in_ns(&permissions, namespace, id), Decision::Deny { .. }),
                    "{id} should be denied in {namespace}"
                );
            }
        }
    }
}

/// The harness ships these rules and can run in front of a mesh that still uses prefixes.
#[test]
fn old_mesh_ids_stay_denied_by_the_root_rules() {
    let permissions = repository_permissions();
    for id in [
        "laptop::mesh-node::update",
        "tenant::laptop::mesh-node::update",
        "laptop::shell::pty::open",
        "laptop::shell::pty::sessions",
        "laptop::shell::scm::commit-message",
        "laptop::shell::ui-state::get",
        "laptop::shell::config-status",
        "laptop::shell::kill-session-jobs",
        "laptop::shell::background::list",
        "laptop::shell::on-config-change",
    ] {
        assert!(
            matches!(
                permissions.check(id, &json!({}), PermissionMode::Manual),
                Decision::Deny { .. }
            ),
            "{id} should be denied"
        );
    }
}

#[test]
fn remote_shell_internals_are_denied_in_every_namespace() {
    for permissions in [
        repository_permissions(),
        permissions_from_yaml(include_str!("../../mesh/iii-permissions.yaml")),
    ] {
        for id in [
            "shell::pty::open",
            "shell::scm::commit-message",
            "shell::ui-state::get",
            "shell::config-status",
            "shell::kill-session-jobs",
            "shell::background::list",
            "shell::background::read",
            "shell::background::stop",
            "shell::background::on-changed",
            "harness::background::on-job-changed",
            "shell::on-config-change",
        ] {
            // The rules as written: they must hold without the old spelling.
            for namespace in ["laptop", "hub"] {
                assert!(
                    matches!(in_ns(&permissions, namespace, id), Decision::Deny { .. }),
                    "{id} should be denied in {namespace}"
                );
            }
        }
    }
}

/// The person's background commands: a command line can hold a secret, and a
/// stop reaches any session's process (chat-harnesses H26).
#[test]
fn background_commands_are_denied_to_agents() {
    let permissions = repository_permissions();
    for id in [
        "iii::background::list",
        "iii::background::read",
        "iii::background::stop",
        "iii::background::on-changed",
        "harness::background::on-job-changed",
        "shell::background::list",
        "claude-code::background::list",
    ] {
        assert!(
            matches!(
                permissions.check(id, &json!({}), PermissionMode::Manual),
                Decision::Deny { .. }
            ),
            "{id} should be denied"
        );
    }
}

#[test]
fn remote_tools_and_mesh_management_need_approval() {
    for permissions in [
        repository_permissions(),
        permissions_from_yaml(include_str!("../../mesh/iii-permissions.yaml")),
    ] {
        for namespace in ["laptop", "hub"] {
            assert!(
                matches!(
                    gate(&permissions, namespace, "shell::exec"),
                    Decision::NeedsApproval
                ),
                "shell::exec in {namespace} should need approval"
            );
        }
        for id in [
            "mesh::nodes::remove",
            "mesh::join::code",
            "mesh::join::cycle",
            "mesh::join::token",
            "mesh::join::revoke",
        ] {
            assert!(
                matches!(
                    permissions.check(id, &json!({}), PermissionMode::Manual),
                    Decision::NeedsApproval
                ),
                "{id} should need approval"
            );
        }
    }
}

/// A bare rule matches every namespace. The mesh release notes say so.
/// `shell::pty::sessions` stays denied on another machine while the
/// `*::shell::pty::*` line is kept: it matches the call's old spelling.
#[test]
fn read_only_allows_cover_every_namespace() {
    let permissions = repository_permissions();
    for id in ["coder::read-file", "coder::search", "coder::tree"] {
        assert!(
            matches!(gate(&permissions, "laptop", id), Decision::Allow { .. }),
            "{id} should be allowed in laptop"
        );
    }
    assert!(matches!(
        gate(&permissions, "laptop", "shell::pty::sessions"),
        Decision::Deny { .. }
    ));
}

#[test]
fn mesh_rules_preserve_local_shell_and_coder_decisions() {
    let permissions = repository_permissions();
    for id in [
        "shell::config-status",
        "shell::pty::open",
        "shell::scm::commit-message",
    ] {
        assert!(
            matches!(
                permissions.check(id, &json!({}), PermissionMode::Manual),
                Decision::Deny { .. }
            ),
            "{id} should remain denied"
        );
    }
    for id in ["shell::pty::sessions", "coder::read-file"] {
        assert!(
            matches!(
                permissions.check(id, &json!({}), PermissionMode::Manual),
                Decision::Allow { .. }
            ),
            "{id} should remain allowed"
        );
    }
    assert!(matches!(
        permissions.check("shell::exec", &json!({}), PermissionMode::Manual),
        Decision::NeedsApproval
    ));
}

#[test]
fn configuration_list_is_allowed() {
    assert!(matches!(
        repository_permissions().check("configuration::list", &json!({}), PermissionMode::Manual),
        Decision::Allow { .. }
    ));
}

#[test]
fn configuration_schema_is_allowed() {
    assert!(matches!(
        repository_permissions().check("configuration::schema", &json!({}), PermissionMode::Manual),
        Decision::Allow { .. }
    ));
}

#[test]
fn configuration_get_needs_approval() {
    assert!(matches!(
        repository_permissions().check(
            "configuration::get",
            &json!({ "id": "database", "raw": true }),
            PermissionMode::Manual
        ),
        Decision::NeedsApproval
    ));
}

#[test]
fn configuration_set_is_denied() {
    assert!(matches!(
        repository_permissions().check("configuration::set", &json!({}), PermissionMode::Manual),
        Decision::Deny { .. }
    ));
}

#[test]
fn session_set_harness_is_denied() {
    assert!(matches!(
        repository_permissions().check("session::set-harness", &json!({}), PermissionMode::Manual),
        Decision::Deny { .. }
    ));
}

/// Moving a chat to another harness, its hand-off text, the old agent's
/// release or its adoption of a session are the person's, never an agent's.
#[test]
fn switching_a_chat_its_handoff_and_an_agents_release_are_denied() {
    let permissions = repository_permissions();
    for id in [
        "harness::switch",
        "harness::handoff::render",
        "acp-codex::harness::release",
        "acp-codex::harness::adopt",
    ] {
        assert!(
            matches!(
                permissions.check(id, &json!({}), PermissionMode::Manual),
                Decision::Deny { .. }
            ),
            "{id} should be denied"
        );
    }
}

#[test]
fn configuration_register_is_denied() {
    assert!(matches!(
        repository_permissions().check(
            "configuration::register",
            &json!({}),
            PermissionMode::Manual
        ),
        Decision::Deny { .. }
    ));
}

/// The new atomic initializer must not bypass the existing configuration-write restrictions.
#[test]
fn configuration_ensure_is_denied() {
    // The atomic register/seed twin must be denied wherever register is, so an
    // agent cannot bypass the schema/seed protection through the new name.
    assert!(matches!(
        repository_permissions().check("configuration::ensure", &json!({}), PermissionMode::Manual),
        Decision::Deny { .. }
    ));
}

/// `harness::on-session-deleted` is the `session::on-deleted` cleanup target, engine
/// plumbing like the other internal harness hooks. Called directly with a live
/// session id, it would wipe that session's turn record and drop its observers.
#[test]
fn harness_on_session_deleted_is_denied() {
    assert!(matches!(
        repository_permissions().check(
            "harness::on-session-deleted",
            &json!({ "session_id": "s_live" }),
            PermissionMode::Manual
        ),
        Decision::Deny { .. }
    ));
}

/// Listing templates reads the templates checkout or the IDE's own cache; it
/// writes nothing in the project, so agents call it without a prompt.
#[test]
fn coder_list_templates_is_allowed() {
    assert!(matches!(
        repository_permissions().check("coder::list-templates", &json!({}), PermissionMode::Manual),
        Decision::Allow { .. }
    ));
}

/// Scaffolding writes a whole worker package, so it stays approval-gated like
/// coder::create-file: no rule, the needs_approval default.
#[test]
fn coder_scaffold_worker_needs_approval() {
    assert!(matches!(
        repository_permissions().check(
            "coder::scaffold-worker",
            &json!({ "template": "worker-node-ade", "name": "my-worker" }),
            PermissionMode::Manual
        ),
        Decision::NeedsApproval
    ));
}

#[test]
fn worktree_reads_ask_first() {
    let permissions = repository_permissions();
    let check = |id: &str| permissions.check(id, &json!({}), PermissionMode::Manual);
    for id in ["worktree::list", "worktree::get", "worktree::status"] {
        assert_eq!(check(id), Decision::NeedsApproval, "{id}");
    }
    assert!(matches!(
        check("worktree::validate"),
        Decision::Allow { .. }
    ));
}

/// Read-only cross-references (kanban #1384): allowed like kanban::ticket::get.
#[test]
fn kanban_ticket_links_is_allowed() {
    assert!(matches!(
        repository_permissions().check(
            "kanban::ticket::links",
            &json!({ "id": "KAN-1" }),
            PermissionMode::Manual
        ),
        Decision::Allow { .. }
    ));
}

/// The kanban reads and the ticket working loop are allowed, including the
/// project, milestone and release lists agents use to file a ticket, and the
/// plan, the proofs and the milestones they write.
#[test]
fn kanban_reads_and_the_ticket_loop_are_allowed() {
    let permissions = repository_permissions();
    for id in [
        "kanban::config::info",
        "kanban::board::get",
        "kanban::overview::get",
        "kanban::ticket::list",
        "kanban::ticket::get",
        "kanban::ticket::links",
        "kanban::ticket::create",
        "kanban::ticket::update",
        "kanban::ticket::claim",
        "kanban::ticket::move",
        "kanban::ticket::criterion",
        "kanban::ticket::plan",
        "kanban::project::list",
        "kanban::milestone::list",
        "kanban::milestone::get",
        "kanban::milestone::create",
        "kanban::milestone::update",
        "kanban::release::list",
        "kanban::comment::create",
        "kanban::comment::list",
        "kanban::activity::list",
        "kanban::agent::list",
        "kanban::member::list",
        "kanban::inbox::list",
    ] {
        assert!(
            matches!(
                permissions.check(id, &json!({}), PermissionMode::Manual),
                Decision::Allow { .. }
            ),
            "{id} should be allowed"
        );
    }
}

/// The deepwork and workflow orchestrators file each run under its own
/// project: a create whose `lead` is `deepwork` or `workflow` is allowed; any
/// other create matches no rule and waits for a person (never a blanket allow
/// or deny).
#[test]
fn only_a_kit_run_project_create_is_allowed() {
    let permissions = repository_permissions();
    for args in [
        json!({"name": "deepwork: goal · a7f442", "lead": "deepwork"}),
        json!({"name": "Billing", "lead": "workflow"}),
    ] {
        assert!(
            matches!(
                permissions.check("kanban::project::create", &args, PermissionMode::Manual),
                Decision::Allow { .. }
            ),
            "{args} should be allowed"
        );
    }
    for args in [json!({}), json!({"name": "Q3", "lead": "tech-lead"})] {
        assert!(
            matches!(
                permissions.check("kanban::project::create", &args, PermissionMode::Manual),
                Decision::NeedsApproval
            ),
            "{args} should wait for a person"
        );
    }
}

/// Planning (projects and how many agents one has, releases, the end of a
/// milestone, label conversion) and ticket deletion are the human's call from
/// the console; agents are denied, as in kanban's own policy. Project creation
/// is the one scoped exception (above). Nor do they call what only the console,
/// the app or the engine does.
#[test]
fn kanban_planning_and_ticket_deletion_are_denied() {
    let permissions = repository_permissions();
    for id in [
        "kanban::ticket::delete",
        "kanban::ticket::restore",
        "kanban::project::update",
        "kanban::project::archive",
        "kanban::project::restore",
        "kanban::project::agents",
        "kanban::milestone::complete",
        "kanban::milestone::reopen",
        "kanban::milestone::delete",
        "kanban::release::create",
        "kanban::release::update",
        "kanban::release::ship",
        "kanban::release::reopen",
        "kanban::release::delete",
        "kanban::label::convert",
        "kanban::mention::search",
        "kanban::mention::get",
        "kanban::mention::project::search",
        "kanban::mention::project::get",
        "kanban::mention::milestone::search",
        "kanban::mention::milestone::get",
        "kanban::working::on-status-changed",
        "kanban::working::on-turn-completed",
    ] {
        assert!(
            matches!(
                permissions.check(id, &json!({}), PermissionMode::Manual),
                Decision::Deny { .. }
            ),
            "{id} should be denied"
        );
    }
}

/// Who sees a board, what goes to the team's and what is restored is the
/// person's to say, in the repository's policy and in kanban's own.
#[test]
fn sharing_a_kanban_board_is_denied_to_agents() {
    for permissions in [
        repository_permissions(),
        permissions_from_yaml(include_str!("../../kanban/iii-permissions.yaml")),
    ] {
        for id in [
            "kanban::team::setup",
            "kanban::team::join",
            "kanban::team::leave",
            "kanban::team::share",
            "kanban::team::hello",
            "kanban::team::call",
            "kanban::team::import",
            "kanban::member::invite",
            "kanban::member::remove",
            "kanban::board::rekey",
            "kanban::backup::create",
            "kanban::backup::restore",
            "kanban::inbox::read",
        ] {
            assert!(
                matches!(
                    permissions.check(id, &json!({}), PermissionMode::Auto),
                    Decision::Deny { .. }
                ),
                "{id} should be denied"
            );
        }
    }
}

/// opengantry's registration hooks are bus-internal: the engine calls them when
/// a worker on the governed listener registers a function or creates an
/// observer, and agents are denied both. gantry::verify and gantry::middleware
/// match no rule and wait for a person.
#[test]
fn gantry_registration_hooks_are_denied() {
    let permissions = repository_permissions();
    for id in [
        "gantry::on-function-registration",
        "gantry::on-observer-registration",
    ] {
        assert!(
            matches!(
                permissions.check(id, &json!({}), PermissionMode::Manual),
                Decision::Deny { .. }
            ),
            "{id} should be denied"
        );
    }
    for id in ["gantry::verify", "gantry::middleware"] {
        assert!(
            matches!(
                permissions.check(id, &json!({}), PermissionMode::Manual),
                Decision::NeedsApproval
            ),
            "{id} should wait for a person"
        );
    }
}

/// The MCP client page writes one allow rule per read function: the exact
/// function id, no modes, and a rule id that starts with `mcp-client:`. A
/// function with no rule is held. This pins the syntax the page depends on.
#[test]
fn page_written_rules_compile_allow_reads_and_hold_writes() {
    let rules = json!([
        "!approval::*",
        { "function": "mcp::linear::list_issues", "action": "allow", "rule_id": "mcp-client:mcp::linear::list_issues" },
        { "function": "mcp::linear::get_issue", "action": "allow", "rule_id": "mcp-client:mcp::linear::get_issue" }
    ]);
    let specs = parse_rules_from_config(&rules);
    assert_eq!(specs.len(), 3, "the parser must keep every rule");
    let permissions = Permissions::compile(&specs).expect("page-written rules should compile");
    for mode in [PermissionMode::Manual, PermissionMode::Auto] {
        for id in ["mcp::linear::list_issues", "mcp::linear::get_issue"] {
            assert_eq!(
                permissions.check(id, &json!({}), mode),
                Decision::Allow {
                    rule_id: format!("mcp-client:{id}")
                },
                "{id} should be allowed in {mode:?}"
            );
        }
        assert_eq!(
            permissions.check("mcp::linear::save_issue", &json!({}), mode),
            Decision::NeedsApproval,
            "a write should wait for a person in {mode:?}"
        );
    }
}

/// A workflow run's budget ledger functions (MOT-6023) are the workflow
/// worker's: agents may call none of them.
#[test]
fn agents_cannot_call_the_run_budget_ledger_functions() {
    let permissions = repository_permissions();
    for id in [
        "harness::budget::get",
        "harness::budget::raise",
        "harness::budget::delete",
    ] {
        assert!(
            matches!(
                permissions.check(id, &json!({ "id": "wf:r1" }), PermissionMode::Manual),
                Decision::Deny { .. }
            ),
            "{id} should be denied"
        );
    }
}

/// Raising an objective's budget lifts a limit a person set (MOT-6192).
#[test]
fn an_agent_waits_for_a_person_to_raise_an_objectives_budget() {
    assert_eq!(
        repository_permissions().check(
            "workflow::objective::raise",
            &json!({ "objective": "wf-kan-1", "max_total_tokens": 2_000 }),
            PermissionMode::Manual,
        ),
        Decision::NeedsApproval
    );
}

/// Agents read the harnesses' accounts; a sign-in, the default account and
/// every other change wait for the person, on the harness's functions as on
/// tmux's. A token is never theirs, whatever the person would approve
/// (harness-hub D105).
#[test]
fn agents_read_accounts_and_ask_the_person_to_change_them() {
    let permissions = repository_permissions();
    let check = |id: &str| permissions.check(id, &json!({}), PermissionMode::Manual);
    for id in [
        "harness::accounts::list",
        "harness::accounts::usage::read",
        "harness::accounts::pins",
    ] {
        assert!(
            matches!(check(id), Decision::Allow { .. }),
            "{id} should be allowed"
        );
    }
    for id in [
        "harness::accounts::resolve",
        "harness::accounts::on-changed",
        "harness::accounts::on-tmux-changed",
        "harness::accounts::on-owner-changed",
        "acme::accounts::credential",
        "claude-code::accounts::credential",
        // What a "Switch now" asks of the Chat harness: the harness's own
        // call, never an agent's (D393, D394).
        "claude-code::accounts::switch-now",
        "claude-code::accounts::stop-holders",
        "provider::openai-codex::accounts::list",
        "provider::antigravity::accounts::list",
        "tmux::accounts::credential",
    ] {
        assert!(
            matches!(check(id), Decision::Deny { .. }),
            "{id} should be denied"
        );
    }
    for id in [
        "harness::accounts::sign_in::start",
        "harness::accounts::sign_in::status",
        "harness::accounts::sign_in::input",
        "harness::accounts::sign_in::cancel",
        "harness::accounts::set_default",
        "harness::accounts::switch_now",
        "harness::accounts::pin",
        "harness::accounts::update",
        "harness::accounts::remove",
        "harness::accounts::rules",
        "harness::accounts::dismiss",
        "tmux::accounts::login_start",
        "tmux::accounts::login_code",
        "tmux::accounts::login_cancel",
        "tmux::accounts::global",
        "tmux::accounts::switch",
    ] {
        assert_eq!(
            check(id),
            Decision::NeedsApproval,
            "{id} should wait for a person"
        );
    }
}
