# iii fx inventory

Written by `.github/scripts/fx_inventory.py`. Do not edit it: change a Worker, run its check, and run the script.

These are the grades of the files in git. `enforced` and `proven` are earned only by a live run, so no file has them.

## Where the catalog stands

| Of | Total | unknown | declared | confirmed |
|---|---|---|---|---|
| Functions | 283 | 14 | 260 | 9 |
| Functions with an effect or a call | 238 | 1 | 237 | 0 |
| Whole chains | 283 | 86 | 188 | 9 |

85 more Workers have no `interface.json`. Every Function of theirs is `unknown`; the source of 24 of them names 259 Functions where it registers them.

## What one fix would touch

Each row is one dependency that nobody could read, or one effect that no case ran, and how many Functions it holds below `confirmed`. A Function can be in several rows, so a fix need not raise all of them.

| Holds back | What | Functions | Close it |
|---|---|---|---|
| 50 | `call session::store::get-meta` | session-manager | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 27 | `connect database:databases.*.host` | database | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 27 | `connect database:databases.*.ssh.host` | database | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 27 | `connect database:databases.*.url` | database | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 27 | `read database:SqliteUrlFile` | database | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 26 | `read database:SqliteJournal` | database | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 23 | `harness::send` | cron, kanban | give the dependency an interface.json, and check this Worker again |
| 23 | `harness::status` | cron, kanban | give the dependency an interface.json, and check this Worker again |
| 23 | `call harness::send` | cron, kanban | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 23 | `call harness::status` | cron, kanban | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 22 | `call kanban::on-change` | kanban | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 21 | `call kanban::on-comment` | kanban | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 21 | `call session::store::put-meta` | session-manager | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 17 | `call configuration::get` | database, http, iii-directory, queue, session-manager, state, storage | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 17 | `get storage:GceMetadata` | storage | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 17 | `post storage:GoogleAccounts` | storage | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 17 | `post storage:GoogleApisToken` | storage | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 17 | `post storage:GoogleOauth` | storage | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 16 | `post storage:buckets.*.endpoint_url` | storage | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |
| 15 | `call session::on-created` | session-manager | its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json |

## The way to `proven`

| Functions |  |  |
|---|---|---|
| 12 (4%) | have a proof | The engine gives them `proven` in a sealed run of the binary that `fx::prove` built. |
| 12 (4%) | have a proof for the whole chain | Only these can answer a caller that wants `proven`. |
| 176 (62%) | can have one now | write its decision apart from its work, and prove it: state/src/decide.rs and state/proofs are an example. |
| 74 (26%) | open a connection | the library of the proofs has no word for a connection: add one to proofs/lean of iii. |
| 20 (7%) | call a target without a name | a proof needs a name for each target. |
| 14 (4%) | could not be read | the check cannot read the Function: add a case that runs the line, or type the effect where the line has it. |

`can have one now` says that each effect has a word in the library of the proofs. It does not say that a law holds, or how much work it is.

### Prove these first

Each one is on the chain of many others, which can not be `proven` before it is.

| Function | Chains that it holds back |
|---|---|
| `session::store::get-meta` | 51 |
| `kanban::on-change` | 22 |
| `kanban::on-comment` | 21 |
| `session::store::put-meta` | 20 |
| `session::on-created` | 15 |
| `session::on-deleted` | 15 |
| `session::on-message-added` | 15 |
| `session::on-message-updated` | 15 |
| `session::on-meta-updated` | 15 |
| `session::on-status-changed` | 15 |
| `session::store::on-events` | 15 |
| `session::store::publish-events` | 13 |
| `database::on-row-changed` | 10 |
| `directory::agents::on-change` | 10 |
| `storage::on-object-created` | 10 |

## By Worker

### cron

19 Functions, 0 with a proof, and 11 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `cron::native-ui` | unknown | unknown |  |  | unreadable: ../crates/native-ui/src/lib.rs:375 did not run, and the check found no effect in its code: the check cannot read what its code does |
| `cron::on-run` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `cron::on-schedule-changed` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `cron::on-tick` | unknown | unknown |  |  | unreadable: src/on_tick.rs:105 did not run, and the check found no effect in its code: the check cannot read what its code does |
| `cron::runs::list` | declared | unknown | `engine::observers::list` | can have one | unknown-dependency: harness::observers::list; unseen-effect: call engine::observers::list; unseen-effect: call harness::observers::list |
| `cron::schedules::agents` | declared | unknown | `router::models::list` | can have one | unknown-dependency: router::models::list; unseen-effect: call engine::functions::info |
| `cron::schedules::create` | declared | unknown | `engine::functions::info` |  | unreadable-target: it calls a target whose id the check could not read; unknown-dependency: harness::schedules::fire; unknown-dependency: harness::send; and 11 more |
| `cron::schedules::delete` | declared | unknown | `engine::functions::info` |  | unreadable-target: it calls a target whose id the check could not read; unknown-dependency: harness::schedules::fire; unknown-dependency: harness::send; and 13 more |
| `cron::schedules::fires` | declared | unknown | `engine::observers::list` | can have one | unknown-dependency: harness::observers::list; unseen-effect: call engine::observers::list; unseen-effect: call harness::observers::list |
| `cron::schedules::get` | declared | unknown | `engine::observers::list` | can have one | unknown-dependency: harness::observers::list; unseen-effect: call engine::observers::list; unseen-effect: call harness::observers::list |
| `cron::schedules::list` | declared | unknown | `engine::observers::list` | can have one | unknown-dependency: harness::observers::list; unseen-effect: call engine::observers::list; unseen-effect: call harness::observers::list |
| `cron::schedules::options` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `cron::schedules::pause` | declared | unknown | `engine::functions::info` |  | unreadable-target: it calls a target whose id the check could not read; unknown-dependency: harness::schedules::fire; unknown-dependency: harness::send; and 13 more |
| `cron::schedules::preview` | declared | unknown | `engine::observers::list` | can have one | unknown-dependency: harness::observers::list; unseen-effect: call engine::observers::list; unseen-effect: call harness::observers::list |
| `cron::schedules::resume` | declared | unknown | `engine::functions::info` |  | unreadable-target: it calls a target whose id the check could not read; unknown-dependency: harness::schedules::fire; unknown-dependency: harness::send; and 13 more |
| `cron::schedules::run` | declared | unknown | `engine::functions::info` |  | unreadable-target: it calls a target whose id the check could not read; unknown-dependency: harness::schedules::fire; unknown-dependency: harness::send; and 13 more |
| `cron::schedules::skip` | declared | unknown | `cron::state::compare-and-set` | can have one | unseen-effect: call cron::on-run; unseen-effect: call cron::on-schedule-changed; unseen-effect: call cron::state::compare-and-set; and 1 more |
| `cron::schedules::update` | declared | unknown | `engine::functions::info` |  | unreadable-target: it calls a target whose id the check could not read; unknown-dependency: harness::schedules::fire; unknown-dependency: harness::send; and 13 more |
| `cron::ui-content` | confirmed | confirmed |  | can have one | no-seal: a file cannot say that a run is sealed |

### database

40 Functions, 0 with a proof, and 10 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `database::beginTransaction` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::browseTable` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::columnStats` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::commitTransaction` | declared | declared |  |  | unseen-effect: call database::on-row-changed; unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; and 7 more |
| `database::deleteConnection` | declared | unknown | `configuration::get` |  | unknown-dependency: secrets::resolve; unseen-effect: call configuration::get; unseen-effect: call configuration::set; and 15 more |
| `database::deleteSavedQuery` | declared | declared |  | can have one | unseen-effect: call state::set |
| `database::describeSchema` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::describeTable` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::distinctValues` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::execute` | declared | declared |  |  | unseen-effect: call database::on-row-changed; unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; and 4 more |
| `database::executeBatch` | declared | declared |  |  | unseen-effect: call database::on-row-changed; unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; and 3 more |
| `database::explain` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::formatSql` | unknown | unknown |  |  | unreadable: src/handlers/format_sql.rs:57 did not run, and the check found no effect in its code: the check cannot read what its code does |
| `database::getConnection` | declared | unknown | `configuration::get` | can have one | unseen-effect: call configuration::get |
| `database::getTableView` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `database::health` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 3 more |
| `database::history` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `database::insertRow` | declared | declared |  |  | unseen-effect: call database::on-row-changed; unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; and 5 more |
| `database::listDatabases` | unknown | unknown |  |  | unreadable: src/config.rs:298 did not run, and the check found no effect in its code: the check cannot read what its code does |
| `database::listSavedQueries` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `database::listTables` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::mention::get` | confirmed | confirmed |  | can have one | no-seal: a file cannot say that a run is sealed |
| `database::mention::search` | unknown | unknown |  |  | unreadable: src/config.rs:271 did not run, and the check found no effect in its code: the check cannot read what its code does |
| `database::on-config-change` | declared | unknown | `configuration::get` |  | unknown-dependency: secrets::resolve; unseen-effect: call configuration::get; unseen-effect: call database::on-row-changed; and 14 more |
| `database::on-row-changed` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `database::on-secret-change` | declared | unknown | `secrets::resolve` |  | unknown-dependency: secrets::resolve; unseen-effect: call database::on-row-changed; unseen-effect: call secrets::resolve; and 13 more |
| `database::prepareStatement` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::query` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::rollbackTransaction` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 6 more |
| `database::runStatement` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 6 more |
| `database::saveConnection` | declared | unknown | `configuration::get` |  | unknown-dependency: secrets::resolve; unseen-effect: call configuration::get; unseen-effect: call configuration::set; and 14 more |
| `database::saveQuery` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `database::saveTableView` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `database::schemaDiagram` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 2 more |
| `database::terminateQuery` | declared | declared |  |  | unseen-effect: call database::on-row-changed; unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; and 7 more |
| `database::testConnection` | declared | unknown | `configuration::get` |  | unknown-dependency: secrets::resolve; unseen-effect: call configuration::get; unseen-effect: call secrets::resolve; and 8 more |
| `database::transaction` | declared | declared |  |  | unseen-effect: call database::on-row-changed; unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; and 5 more |
| `database::transactionExecute` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 6 more |
| `database::transactionQuery` | declared | declared |  |  | unseen-effect: connect database:databases.*.host; unseen-effect: connect database:databases.*.ssh.host; unseen-effect: connect database:databases.*.url; and 6 more |
| `database::ui-content` | confirmed | confirmed |  | can have one | no-seal: a file cannot say that a run is sealed |

### http

5 Functions, 0 with a proof, and 5 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `http::configuration-id` | confirmed | confirmed |  | can have one | no-seal: a file cannot say that a run is sealed |
| `http::on-config-change` | declared | unknown | `configuration::get` | can have one | unseen-effect: call configuration::get; unseen-effect: call http::on-request |
| `http::on-request` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `http::status` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `http::webhook-listener::status` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |

### iii-directory

48 Functions, 0 with a proof, and 34 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `directory::agents::create` | declared | declared |  | can have one | unseen-effect: call directory::agents::on-change; unseen-effect: write iii-directory:AgentsFolder |
| `directory::agents::delete` | declared | declared |  | can have one | unseen-effect: call directory::agents::on-change; unseen-effect: delete iii-directory:AgentsFolder; unseen-effect: delete iii-directory:GlobalAgentsFolder |
| `directory::agents::functions::add` | declared | declared |  | can have one | unseen-effect: call directory::agents::on-change; unseen-effect: write iii-directory:AgentsFolder; unseen-effect: write iii-directory:GlobalAgentsFolder |
| `directory::agents::functions::remove` | declared | declared |  | can have one | unseen-effect: call directory::agents::on-change; unseen-effect: write iii-directory:AgentsFolder; unseen-effect: write iii-directory:GlobalAgentsFolder |
| `directory::agents::get` | declared | unknown | `engine::functions::info` | can have one | unknown-dependency: compose::status; unseen-effect: call compose::status; unseen-effect: call engine::functions::info |
| `directory::agents::list` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::agents::on-change` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::agents::update` | declared | declared |  | can have one | unseen-effect: call directory::agents::on-change; unseen-effect: write iii-directory:AgentsFolder; unseen-effect: write iii-directory:GlobalAgentsFolder |
| `directory::download-kit` | declared | unknown | `engine::health::check` |  | unknown-dependency: compose::status; unknown-dependency: compose::add; unknown-dependency: compose::remove; and 20 more |
| `directory::engine::functions::info` | declared | unknown | `engine::functions::info` | can have one | unseen-effect: call engine::functions::info |
| `directory::hint-preview` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::kits::apply` | declared | unknown | `engine::health::check` |  | unknown-dependency: compose::status; unknown-dependency: compose::add; unknown-dependency: compose::remove; and 23 more |
| `directory::kits::check-updates` | declared | unknown | `engine::health::check` |  | unseen-effect: call directory::kits::on-change; unseen-effect: call engine::health::check; unseen-effect: post iii-directory:registry_url |
| `directory::kits::diff` | declared | unknown | `engine::health::check` |  | unseen-effect: call engine::health::check; unseen-effect: get iii-directory:registry_url; unseen-effect: read iii-directory:AgentsFolder; and 3 more |
| `directory::kits::discard` | declared | declared |  | can have one | unseen-effect: call directory::kits::on-change |
| `directory::kits::get` | declared | unknown | `engine::health::check` |  | unseen-effect: call engine::health::check; unseen-effect: delete iii-directory:ProjectFolder; unseen-effect: get iii-directory:registry_url; and 2 more |
| `directory::kits::ignore` | declared | declared |  | can have one | unseen-effect: call directory::kits::on-change; unseen-effect: delete iii-directory:ProjectFolder |
| `directory::kits::list` | declared | declared |  | can have one | unseen-effect: delete iii-directory:ProjectFolder; unseen-effect: read iii-directory:ClaudeSkillsFolder; unseen-effect: read iii-directory:KitAgentsSkillsFolder |
| `directory::kits::on-change` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::kits::plan` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::kits::plan-update` | declared | unknown | `engine::health::check` |  | unknown-dependency: compose::status; unseen-effect: call compose::status; unseen-effect: call directory::kits::on-change; and 7 more |
| `directory::kits::remove` | declared | unknown | `compose::status` | can have one | unknown-dependency: compose::status; unseen-effect: call compose::status; unseen-effect: call directory::kits::on-change; and 4 more |
| `directory::on-config-change` | declared | unknown | `configuration::get` | can have one | unseen-effect: call configuration::get; unseen-effect: read iii-directory:SearchModel |
| `directory::on-functions-change` | declared | unknown | `engine::functions::list` | can have one | unseen-effect: call engine::functions::info; unseen-effect: call engine::functions::list; unseen-effect: read iii-directory:SearchModel |
| `directory::pre-generate` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::registry::kits::info` | declared | unknown | `engine::health::check` |  | unseen-effect: call engine::health::check |
| `directory::registry::kits::list` | declared | declared |  |  | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::registry::workers::info` | declared | declared |  |  | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::registry::workers::list` | declared | declared |  |  | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::search_functions` | declared | unknown | `engine::observers::list` |  | unknown-dependency: judge::models::list; unknown-dependency: judge::evaluate; unknown-dependency: compose::status; and 5 more |
| `directory::skills::create` | declared | unknown | `compose::status` | can have one | unknown-dependency: compose::status; unseen-effect: call compose::status; unseen-effect: call directory::skills::on-change |
| `directory::skills::delete` | declared | unknown | `compose::status` | can have one | unknown-dependency: compose::status; unseen-effect: call compose::status; unseen-effect: call directory::skills::on-change |
| `directory::skills::download` | declared | declared |  |  | unseen-effect: call directory::agents::on-change; unseen-effect: call directory::skills::on-change; unseen-effect: call directory::system-prompts::on-change; and 1 more |
| `directory::skills::download_from_registry` | declared | declared |  |  | unseen-effect: call directory::agents::on-change; unseen-effect: call directory::skills::on-change; unseen-effect: call directory::system-prompts::on-change |
| `directory::skills::download_from_repo` | unknown | unknown |  |  | unreadable: tcp git.fx.test:443: seen, no type on a line that ran; unseen-effect: call directory::agents::on-change; unseen-effect: call directory::skills::on-change; and 6 more |
| `directory::skills::get` | declared | unknown | `compose::status` | can have one | unknown-dependency: compose::status; unseen-effect: call compose::status |
| `directory::skills::index` | declared | unknown | `compose::status` | can have one | unknown-dependency: compose::status; unseen-effect: call compose::status |
| `directory::skills::list` | declared | unknown | `compose::status` | can have one | unknown-dependency: compose::status; unseen-effect: call compose::status |
| `directory::skills::on-change` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::skills::update` | declared | unknown | `compose::status` | can have one | unknown-dependency: compose::status; unseen-effect: call compose::status; unseen-effect: call directory::skills::on-change |
| `directory::system-prompts::create` | declared | declared |  | can have one | unseen-effect: call directory::system-prompts::on-change |
| `directory::system-prompts::delete` | declared | declared |  | can have one | unseen-effect: call directory::system-prompts::on-change |
| `directory::system-prompts::get` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::system-prompts::list` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::system-prompts::on-change` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `directory::system-prompts::update` | declared | declared |  | can have one | unseen-effect: call directory::system-prompts::on-change |
| `iii-directory::ui-content` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `provider::minilm::embed` | declared | declared |  | can have one | unseen-effect: read iii-directory:SearchModel |

### kanban

41 Functions, 0 with a proof, and 39 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `kanban::activity::list` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::agent::list` | declared | declared |  | can have one | unseen-effect: call directory::agents::list |
| `kanban::board::get` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::comment::create` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::comment::list` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::config::info` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::dispatch::on-turn-completed` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::label::convert` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::mention::get` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::mention::search` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::native-ui` | unknown | unknown |  |  | unreadable: no case calls it (../crates/native-ui/src/lib.rs:369 did not run), and the check found no effect in its code: the check cannot read what its code does |
| `kanban::on-change` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::on-comment` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::on-config-change` | declared | unknown | `configuration::get` |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: call kanban::on-change |
| `kanban::project::archive` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::project::create` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::project::list` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::project::restore` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::project::update` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::question::answer` | declared | unknown | `harness::ask::answer` | can have one | unknown-dependency: harness::ask::answer; unseen-effect: call harness::ask::answer; unseen-effect: call kanban::on-change; and 1 more |
| `kanban::question::list` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::question::on-ask` | declared | declared |  | can have one | unseen-effect: call kanban::on-change; unseen-effect: call kanban::on-comment; unseen-effect: call session::get |
| `kanban::question::on-ask-settled` | declared | declared |  | can have one | unseen-effect: call kanban::on-change; unseen-effect: call kanban::on-comment; unseen-effect: call session::get |
| `kanban::question::record` | declared | declared |  | can have one | unseen-effect: call kanban::on-change; unseen-effect: call kanban::on-comment |
| `kanban::release::create` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::release::delete` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::release::list` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::release::reopen` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::release::ship` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::release::update` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::sessions::links` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::ticket::create` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::ticket::delete` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::ticket::get` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::ticket::links` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::ticket::list` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::ticket::lookup` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `kanban::ticket::move` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::ticket::restore` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::ticket::update` | declared | unknown | `harness::status` | can have one | unknown-dependency: harness::status; unknown-dependency: harness::send; unseen-effect: call harness::send; and 3 more |
| `kanban::ui-content` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |

### queue

13 Functions, 0 with a proof, and 2 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `engine::queue::dlq_messages` | declared | declared |  |  | unseen-effect: connect queue:adapter.config.amqp_url; unseen-effect: delete queue:Jobs; unseen-effect: write queue:Jobs |
| `engine::queue::dlq_topics` | declared | declared |  |  | unseen-effect: connect queue:adapter.config.amqp_url |
| `engine::queue::enqueue` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `engine::queue::list_topics` | declared | declared |  |  | unseen-effect: connect queue:adapter.config.amqp_url |
| `engine::queue::topic_stats` | declared | declared |  |  | unseen-effect: connect queue:adapter.config.amqp_url |
| `iii::durable::publish` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `iii::queue::discard_message` | declared | declared |  |  | unseen-effect: connect queue:adapter.config.amqp_url |
| `iii::queue::redrive` | declared | declared |  |  | unseen-effect: connect queue:adapter.config.amqp_url; unseen-effect: delete queue:Jobs |
| `iii::queue::redrive_message` | declared | declared |  |  | unseen-effect: connect queue:adapter.config.amqp_url; unseen-effect: delete queue:Jobs |
| `queue::define` | declared | unknown | `configuration::register` |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: call configuration::ensure; unseen-effect: call configuration::get; and 6 more |
| `queue::on-config-change` | declared | unknown | `configuration::get` |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: call configuration::get; unseen-effect: call engine::functions::info; and 7 more |
| `queue::on-engine-change` | unknown | unknown |  |  | unreadable: src/subscribers.rs:167 did not run, and the check found no effect in its code: the check cannot read what its code does |
| `queue::on-message` | unknown | unknown |  |  | unreadable: src/on_message.rs:125 did not run, and the check found no effect in its code: the check cannot read what its code does |

### session-manager

62 Functions, 0 with a proof, and 62 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `session::append` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 10 more |
| `session::append-many` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 11 more |
| `session::archive` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 8 more |
| `session::attachments::mention::get` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-attachments; unseen-effect: call session::store::list-metas |
| `session::attachments::mention::search` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-attachments; unseen-effect: call session::store::list-metas |
| `session::config-status` | confirmed | confirmed |  | can have one | no-seal: a file cannot say that a run is sealed |
| `session::create` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 7 more |
| `session::delete` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 11 more |
| `session::delete-attachment` | declared | declared |  | can have one | unseen-effect: call session::store::delete-attachment; unseen-effect: call session::store::get-entries; unseen-effect: call session::store::get-meta; and 4 more |
| `session::ensure` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 7 more |
| `session::fork` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 14 more |
| `session::get` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta |
| `session::get-attachment` | declared | declared |  | can have one | unseen-effect: call session::store::get-attachment; unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-attachments |
| `session::get-message` | declared | declared |  | can have one | unseen-effect: call session::store::get-entry; unseen-effect: call session::store::get-meta |
| `session::list` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-metas; unseen-effect: call session::store::stored-sizes |
| `session::list-attachments` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-attachments |
| `session::mention::get` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-attachments; unseen-effect: call session::store::list-metas |
| `session::mention::search` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-attachments; unseen-effect: call session::store::list-metas |
| `session::messages` | declared | declared |  | can have one | unseen-effect: call session::store::get-active-leaf; unseen-effect: call session::store::get-entries; unseen-effect: call session::store::get-meta; and 2 more |
| `session::messages-range` | declared | declared |  | can have one | unseen-effect: call session::store::get-active-leaf; unseen-effect: call session::store::get-entries; unseen-effect: call session::store::get-meta; and 2 more |
| `session::messages-tail` | declared | declared |  | can have one | unseen-effect: call session::store::get-active-leaf; unseen-effect: call session::store::get-entries; unseen-effect: call session::store::get-meta; and 2 more |
| `session::on-config-change` | declared | unknown | `configuration::get` | can have one | unseen-effect: call configuration::get; unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; and 9 more |
| `session::on-created` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `session::on-deleted` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `session::on-message-added` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `session::on-message-updated` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `session::on-meta-updated` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `session::on-status-changed` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `session::patch-meta` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 8 more |
| `session::put-attachment` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::put-attachment; unseen-effect: read session-manager:Sessions |
| `session::read-attachment` | declared | unknown | `engine::functions::info` | can have one | unknown-dependency: document::to-markdown; unseen-effect: call document::to-markdown; unseen-effect: call engine::functions::info; and 4 more |
| `session::search` | declared | declared |  | can have one | unseen-effect: call session::store::get-entries; unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-entries; and 2 more |
| `session::set-active-leaf` | declared | declared |  | can have one | unseen-effect: call session::store::get-entry; unseen-effect: call session::store::get-meta; unseen-effect: call session::store::put-meta; and 1 more |
| `session::set-draft` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-attachments; unseen-effect: call session::store::put-meta |
| `session::set-harness` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 8 more |
| `session::set-meta` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 8 more |
| `session::set-status` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 8 more |
| `session::sizes` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-metas; unseen-effect: call session::store::stored-sizes |
| `session::store::commit-append` | declared | declared |  | can have one | unseen-effect: call session::store::commit-append; unseen-effect: call session::store::get-meta; unseen-effect: call session::store::put-meta |
| `session::store::delete-active-leaf` | declared | declared |  | can have one | unseen-effect: call session::store::delete-active-leaf; unseen-effect: call session::store::get-meta; unseen-effect: call session::store::put-meta; and 1 more |
| `session::store::delete-attachment` | declared | declared |  | can have one | unseen-effect: call session::store::delete-attachment; unseen-effect: call session::store::get-meta; unseen-effect: read session-manager:Sessions |
| `session::store::delete-attachments` | declared | declared |  | can have one | unseen-effect: call session::store::delete-attachments |
| `session::store::delete-entries` | declared | declared |  | can have one | unseen-effect: call session::store::delete-entries; unseen-effect: call session::store::get-meta; unseen-effect: delete session-manager:Sessions |
| `session::store::delete-meta` | declared | declared |  | can have one | unseen-effect: call session::store::delete-meta; unseen-effect: call session::store::get-meta; unseen-effect: write session-manager:Sessions |
| `session::store::get-active-leaf` | declared | declared |  | can have one | unseen-effect: call session::store::get-active-leaf; unseen-effect: call session::store::get-meta; unseen-effect: read session-manager:Sessions |
| `session::store::get-attachment` | declared | declared |  | can have one | unseen-effect: call session::store::get-attachment |
| `session::store::get-entries` | declared | declared |  | can have one | unseen-effect: call session::store::get-entries; unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-entries |
| `session::store::get-entry` | declared | declared |  | can have one | unseen-effect: call session::store::get-entry; unseen-effect: call session::store::get-meta |
| `session::store::get-meta` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: read session-manager:Sessions |
| `session::store::list-attachments` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-attachments |
| `session::store::list-entries` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-entries |
| `session::store::list-entry-summaries` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-entries; unseen-effect: call session::store::list-entry-summaries |
| `session::store::list-metas` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::list-metas |
| `session::store::on-events` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `session::store::publish-events` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 4 more |
| `session::store::put-attachment` | declared | declared |  | can have one | unseen-effect: call session::store::put-attachment |
| `session::store::put-entry` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::put-entry; unseen-effect: call session::store::put-meta; and 1 more |
| `session::store::put-meta` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::put-meta |
| `session::store::set-active-leaf` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::put-meta; unseen-effect: call session::store::set-active-leaf; and 1 more |
| `session::store::stored-sizes` | declared | declared |  | can have one | unseen-effect: call session::store::get-meta; unseen-effect: call session::store::stored-sizes |
| `session::unarchive` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 8 more |
| `session::update-message` | declared | declared |  | can have one | unseen-effect: call session::on-created; unseen-effect: call session::on-deleted; unseen-effect: call session::on-message-added; and 9 more |

### state

21 Functions, 12 with a proof, and 5 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `cron::state::compare-and-set` | unknown | unknown |  |  | unregistered-id: the check found no registration of it in the code that the scan reads (the scan cannot read the id at ../crates/console-ui/src/lib.rs:75, ../crates/console-ui/src/lib.rs:307, src/functions.rs:1320, src/functions.rs:1349, src/functions.rs:1379) |
| `cron::state::get` | unknown | unknown |  |  | unregistered-id: the check found no registration of it in the code that the scan reads (the scan cannot read the id at ../crates/console-ui/src/lib.rs:75, ../crates/console-ui/src/lib.rs:307, src/functions.rs:1320, src/functions.rs:1349, src/functions.rs:1379) |
| `cron::state::list` | unknown | unknown |  |  | unregistered-id: the check found no registration of it in the code that the scan reads (the scan cannot read the id at ../crates/console-ui/src/lib.rs:75, ../crates/console-ui/src/lib.rs:307, src/functions.rs:1320, src/functions.rs:1349, src/functions.rs:1379) |
| `state::barrier` | declared | declared |  | yes, and its chain | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `state::claim-namespace` | declared | unknown | `engine::workers::list` | can have one | unseen-effect: call engine::workers::list; unseen-effect: delete state:Entry; unseen-effect: read state:Entry |
| `state::compare-and-set` | declared | declared |  | yes, and its chain | unseen-effect: call state::on-changed |
| `state::delete` | declared | declared |  | yes, and its chain | unseen-effect: call state::on-changed |
| `state::entries` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `state::get` | declared | declared |  | yes, and its chain | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `state::list` | declared | declared |  | yes, and its chain | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `state::list_groups` | declared | declared |  | yes, and its chain | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `state::list_keys` | declared | declared |  | yes, and its chain | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `state::native-ui` | unknown | unknown |  |  | unreadable: no case calls it (../crates/native-ui/src/lib.rs:369 did not run), and the check found no effect in its code: the check cannot read what its code does |
| `state::on-changed` | declared | declared |  | yes, and its chain | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `state::on-config-change` | declared | unknown | `configuration::get` | can have one | unseen-effect: call configuration::get; unseen-effect: delete state:Entry; unseen-effect: write state:Entry |
| `state::scope-options` | declared | declared |  | yes, and its chain | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `state::scopes` | declared | declared |  | yes, and its chain | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `state::set` | declared | declared |  | yes, and its chain | unseen-effect: call state::on-changed |
| `state::ui-content` | confirmed | confirmed |  | can have one | no-seal: a file cannot say that a run is sealed |
| `state::update` | declared | declared |  | yes, and its chain | unseen-effect: call state::on-changed |
| `state::watchers` | declared | unknown | `engine::observers::list` | can have one | unseen-effect: call engine::observers::list |

### storage

30 Functions, 0 with a proof, and 6 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `storage::abortMultipartUpload` | declared | declared |  |  | unseen-effect: post storage:buckets.*.endpoint_url |
| `storage::completeMultipartUpload` | declared | declared |  |  | unseen-effect: post storage:buckets.*.endpoint_url |
| `storage::copyObject` | declared | declared |  |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: call storage::on-object-created; unseen-effect: delete storage:LocalObjects; and 7 more |
| `storage::createMultipartUpload` | declared | declared |  |  | unseen-effect: post storage:buckets.*.endpoint_url |
| `storage::deleteBucket` | declared | unknown | `configuration::get` |  | unknown-dependency: secrets::resolve; unseen-effect: call configuration::get; unseen-effect: call configuration::set; and 16 more |
| `storage::deleteObject` | declared | declared |  |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: call storage::on-object-deleted; unseen-effect: get storage:GceMetadata; and 5 more |
| `storage::deleteObjects` | declared | declared |  |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: call storage::on-object-deleted; unseen-effect: get storage:GceMetadata; and 5 more |
| `storage::getBucket` | declared | unknown | `configuration::get` | can have one | unseen-effect: call configuration::get |
| `storage::getObject` | declared | declared |  |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: get storage:GceMetadata; unseen-effect: get storage:buckets.*.endpoint_url; and 4 more |
| `storage::headObject` | declared | declared |  |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: get storage:GceMetadata; unseen-effect: get storage:buckets.*.endpoint_url; and 4 more |
| `storage::listBuckets` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `storage::listMultipartParts` | declared | declared |  |  | unseen-effect: get storage:buckets.*.endpoint_url |
| `storage::listObjects` | declared | declared |  |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: get storage:GceMetadata; unseen-effect: get storage:buckets.*.endpoint_url; and 4 more |
| `storage::moveObject` | declared | declared |  |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: call storage::on-object-created; unseen-effect: call storage::on-object-deleted; and 7 more |
| `storage::multipartCapabilities` | declared | declared |  |  | unseen-effect: get storage:buckets.*.endpoint_url |
| `storage::on-config-change` | declared | unknown | `configuration::get` |  | unknown-dependency: secrets::resolve; unseen-effect: call configuration::get; unseen-effect: call secrets::resolve; and 15 more |
| `storage::on-object-created` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `storage::on-object-deleted` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `storage::on-secret-change` | declared | unknown | `configuration::get` |  | unknown-dependency: secrets::resolve; unseen-effect: call configuration::get; unseen-effect: call secrets::resolve; and 20 more |
| `storage::presignPost` | declared | declared |  | can have one | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `storage::presignUploadPart` | declared | declared |  |  | unrun-line: nothing in interface.json says why: a line that no case ran, or a case that failed |
| `storage::presignUrl` | declared | declared |  |  | unseen-effect: get storage:GceMetadata; unseen-effect: post storage:GoogleAccounts; unseen-effect: post storage:GoogleApisToken; and 3 more |
| `storage::putObject` | declared | declared |  |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: call storage::on-object-created; unseen-effect: get storage:GceMetadata; and 5 more |
| `storage::saveBucket` | declared | unknown | `configuration::get` |  | unknown-dependency: secrets::resolve; unseen-effect: call configuration::get; unseen-effect: call configuration::set; and 17 more |
| `storage::testBucket` | declared | unknown | `configuration::get` |  | unreadable-target: it calls a target whose id the check could not read; unknown-dependency: secrets::resolve; unseen-effect: call configuration::get; and 9 more |
| `storage::ui-content` | confirmed | confirmed |  | can have one | no-seal: a file cannot say that a run is sealed |
| `storage::uploadAbort` | declared | declared |  |  | unseen-effect: delete storage:LocalObjects; unseen-effect: delete storage:UploadSessions; unseen-effect: post storage:buckets.*.endpoint_url; and 1 more |
| `storage::uploadChunk` | declared | declared |  |  | unseen-effect: delete storage:LocalObjects; unseen-effect: delete storage:UploadSessions; unseen-effect: get storage:GceMetadata; and 7 more |
| `storage::uploadFinish` | declared | declared |  |  | unseen-effect: call storage::on-object-created; unseen-effect: delete storage:LocalObjects; unseen-effect: delete storage:UploadSessions; and 9 more |
| `storage::uploadStart` | declared | declared |  |  | unreadable-target: it calls a target whose id the check could not read; unseen-effect: delete storage:LocalObjects; unseen-effect: delete storage:UploadSessions; and 8 more |

### web

4 Functions, 0 with a proof, and 2 more that can have one now.

| Function | Grade | Chain | Set by | Proof | Next grade needs |
|---|---|---|---|---|---|
| `web::fetch` | unknown | unknown |  |  | unreadable: tcp 93.184.216.34:80: seen, no type on a line that ran; unreadable: GET 93.184.216.34:80: seen, no type on a line that ran; unreadable: POST 93.184.216.34:80: seen, no type on a line that ran |
| `web::inject-guidance` | confirmed | confirmed |  | can have one | no-seal: a file cannot say that a run is sealed |
| `web::on-config-change` | declared | unknown | `configuration::get` |  | unreadable-target: it calls a target whose id the check could not read |
| `web::ui-content` | confirmed | confirmed |  | can have one | no-seal: a file cannot say that a run is sealed |

## Workers without an interface

| Worker | Functions that its source names |
|---|---|
| a2ui | `generated-a2ui::surface` |
| acp | none that the script can read |
| acp-client | none that the script can read |
| ade | `acp-opencode::harness::adopt`, `ade::compose::container`, `ade::compose::edit`, `ade::compose::inspect`, `ade::compose::project`, `ade::compose::search`, `ade::compose::versions`, `ade::context::inject-guidance`, `ade::context::list`, `ade::context::remove`, `ade::context::save`, `ade::conversations::attach`, `ade::conversations::discover`, `ade::conversations::import`, `ade::conversations::preview`, `ade::onboarding::get`, `ade::onboarding::prompts`, `ade::onboarding::scan`, `ade::onboarding::set`, `ade::status`, `ade::ui-manifest`, `ade::workspace::close`, `ade::workspace::get`, `ade::workspace::list`, `ade::workspace::open`, `ade::workspace::set`, `payments::charge::record`, `payments::charge::refund`, `payments::ledger::reconcile`, `payments::webhook::stripe`, `session::append-many`, `session::create`, `session::delete`, `session::patch-meta` |
| approval-gate | `approval-gate::configuration-id`, `harness::filesystem::grant`, `harness::filesystem::grants`, `harness::function::resolve`, `ide::configuration-id`, `recorder::on_created`, `recorder::on_resolved`, `session::get`, `test-policy::approved`, `test-policy::check`, `test-policy::hold`, `test-policy::once`, `test-policy::seen`, `test-policy::slow-hold`, `test-policy::yes`, `test-vault::set` |
| bridge | none that the script can read |
| browser | none that the script can read |
| canvas | none that the script can read |
| claude-code | `claude::agents::list`, `claude::agents::stop`, `claude::auth::status`, `claude::run`, `claude::sessions::list`, `claude::start`, `claude::status`, `claude::stop`, `claude::task`, `claude::terminal::activity`, `claude::terminal::describe` |
| code-runner | `code-runner::ui-content` |
| codex | `codex::run`, `codex::sessions::list`, `codex::start`, `codex::status`, `codex::stop` |
| computer | none that the script can read |
| context-manager | none that the script can read |
| control-plane | `control-plane::assumptions::list`, `control-plane::availability-updated`, `control-plane::config-updated`, `control-plane::configuration-id`, `control-plane::controller::open`, `control-plane::decided::list`, `control-plane::digest`, `control-plane::needs-you::list`, `control-plane::on-changed`, `control-plane::overview`, `control-plane::source-changed`, `control-plane::summary::refresh`, `control-plane::turn-completed`, `control-plane::turn-started`, `control-plane::ui-content`, `control-plane::watch` |
| cursor | `cursor::auth::status`, `cursor::models::list`, `cursor::run`, `cursor::sessions::list`, `cursor::start`, `cursor::status`, `cursor::stop`, `cursor::usage`, `provider::cursor::abort`, `provider::cursor::on_router_ready`, `provider::cursor::refresh_models`, `provider::cursor::stream` |
| devin | `devin::api`, `devin::pr-review::status`, `devin::pr-review::trigger`, `devin::run`, `devin::session::create`, `devin::session::get`, `devin::session::message`, `devin::sessions::list`, `devin::start`, `devin::status`, `devin::stop` |
| document | none that the script can read |
| email | `email::accounts::list`, `email::attachment::get`, `email::flag`, `email::get`, `email::list`, `email::move`, `email::search`, `email::send` |
| eval | none that the script can read |
| fp | none that the script can read |
| github | `github::pr::event-detail`, `github::pr::recover`, `github::pr::unwatch`, `github::pr::watch`, `github::pr::watch-status`, `github::webhooks::maintain`, `github::webhooks::process`, `github::webhooks::receive`, `github::webhooks::tunnel-changed` |
| grok | `grok::run`, `grok::sessions::list`, `grok::start`, `grok::status`, `grok::stop` |
| harness | `test::finish` |
| hermes | `hermes::run`, `hermes::send`, `hermes::sessions::list`, `hermes::start`, `hermes::status`, `hermes::stop` |
| ide | `coder::change-diff`, `shell::config-status`, `shell::exec`, `shell::exec_bg`, `shell::kill`, `shell::kill-session-jobs`, `shell::list`, `shell::pty::adopt`, `shell::pty::attach`, `shell::pty::close`, `shell::pty::detach`, `shell::pty::open`, `shell::pty::resize`, `shell::pty::sessions`, `shell::pty::write`, `shell::status`, `shell::turns::get`, `shell::turns::list`, `shell::turns::revert`, `shell::workspace::list`, `shell::workspace::read-bytes`, `shell::workspace::roots`, `shell::workspace::validate` |
| iii-cloud | none that the script can read |
| image-resize | `image_resize::resize` |
| ios-simulator | none that the script can read |
| judge | none that the script can read |
| judge-clef | none that the script can read |
| judge-decider | none that the script can read |
| judge-laya | none that the script can read |
| judge-openai | none that the script can read |
| judge-semif | none that the script can read |
| judge-typesafe | none that the script can read |
| llm-router | none that the script can read |
| lsp | none that the script can read |
| mcp-client | none that the script can read |
| mcp-server | none that the script can read |
| memory | none that the script can read |
| memory-consolidate | none that the script can read |
| mesh | none that the script can read |
| onboarding | `learn-iii::progress::get`, `learn-iii::steps::complete`, `learn-iii::steps::reset`, `learn-iii::subscribe`, `learn-iii::tours::get`, `learn-iii::tours::list`, `learn-iii::ui-content` |
| opencode | `opencode::run`, `opencode::sessions::list`, `opencode::start`, `opencode::status`, `opencode::stop` |
| opengantry | none that the script can read |
| openwiki | `openwiki::ask`, `openwiki::ask-question`, `openwiki::cron::refresh-due`, `openwiki::delete`, `openwiki::diagram`, `openwiki::export-agents-md`, `openwiki::gen-stats`, `openwiki::generate`, `openwiki::http::ask`, `openwiki::http::diagram`, `openwiki::http::events`, `openwiki::http::models`, `openwiki::http::page-get`, `openwiki::http::pages-list`, `openwiki::http::refresh`, `openwiki::http::schedule-set`, `openwiki::http::search`, `openwiki::http::ui`, `openwiki::http::wiki-delete`, `openwiki::http::wiki-get`, `openwiki::http::wiki-status`, `openwiki::http::wikis-create`, `openwiki::http::wikis-list`, `openwiki::lint`, `openwiki::models`, `openwiki::on-turn-completed`, `openwiki::on-turn-started`, `openwiki::page`, `openwiki::pages`, `openwiki::read-wiki-contents`, `openwiki::read-wiki-structure`, `openwiki::refresh`, `openwiki::search`, `openwiki::set-schedule`, `openwiki::src::grep`, `openwiki::src::list`, `openwiki::src::read`, `openwiki::status`, `openwiki::wiki`, `openwiki::wikis`, `openwiki::write-page` |
| pdf | none that the script can read |
| pi | `pi::auth::status`, `pi::follow_up`, `pi::run`, `pi::sessions::list`, `pi::start`, `pi::status`, `pi::steer`, `pi::stop`, `pi::task`, `pi::terminal::activity`, `pi::terminal::describe` |
| provider-anthropic | none that the script can read |
| provider-antigravity | none that the script can read |
| provider-claude-code | none that the script can read |
| provider-command-code | none that the script can read |
| provider-deepseek | none that the script can read |
| provider-elevenlabs | none that the script can read |
| provider-gemini | none that the script can read |
| provider-github-copilot | none that the script can read |
| provider-kimi | none that the script can read |
| provider-llamacpp | none that the script can read |
| provider-openai | none that the script can read |
| provider-openai-codex | none that the script can read |
| provider-opencode-go | none that the script can read |
| provider-openrouter | none that the script can read |
| provider-sarvam | none that the script can read |
| provider-xai | none that the script can read |
| provider-zai | none that the script can read |
| pubsub | none that the script can read |
| rbac-proxy | none that the script can read |
| sandbox-code-runner | none that the script can read |
| sandbox-libkrun | `bench::echo-0`, `bench::local`, `bench::sink`, `bench::slow`, `bench::target`, `sandbox-libkrun::adapter::info`, `sandbox-libkrun::catalog::list`, `sandbox-libkrun::create`, `sandbox-libkrun::exec`, `sandbox-libkrun::fs::chmod`, `sandbox-libkrun::fs::grep`, `sandbox-libkrun::fs::ls`, `sandbox-libkrun::fs::mkdir`, `sandbox-libkrun::fs::mv`, `sandbox-libkrun::fs::read`, `sandbox-libkrun::fs::rm`, `sandbox-libkrun::fs::sed`, `sandbox-libkrun::fs::stat`, `sandbox-libkrun::fs::write`, `sandbox-libkrun::list`, `sandbox-libkrun::network::events`, `sandbox-libkrun::network::set`, `sandbox-libkrun::run`, `sandbox-libkrun::stop` |
| secrets | none that the script can read |
| security-scan | none that the script can read |
| sentinel | none that the script can read |
| slack | none that the script can read |
| stories | none that the script can read |
| system | none that the script can read |
| tailscale | none that the script can read |
| telegram-bot | none that the script can read |
| tmux | none that the script can read |
| tunnel | none that the script can read |
| ui-runtime | none that the script can read |
| voice | none that the script can read |
| vscode | `vscode::delete`, `vscode::instances::list`, `vscode::start`, `vscode::stop`, `vscode::ui-content` |
| whatsapp | `go-smoke::event` |
| workflow | `workflow::node-result`, `workflow::start`, `workflow::status`, `workflow::stop`, `workflow::tick` |
| worktree | none that the script can read |
