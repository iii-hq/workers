# All workers in iii, together

Written by `lang/tests/all.py`. The most serious is first, in each worker and among them. Nothing here is a pass because a README explains it: such a line only says so.

- **build** (2027-01-02 04:38, dev builds): 74 of 83 check, pass their tests and are built; programs 91 MB, the folder 253 MB
- **live** (2027-01-02 04:42, dev builds): 73 of 74 connect (9 are not built), 1573 functions; 361 MB together, the most iii-directory 79, ade 15, canvas 7, kanban 7, database 6; the engine 289 MB; not in iii: harness, ide; no program for database, image-resize
- **calls** (2027-01-02 04:42, dev builds): 204 functions that only read (of 1225): 111 answered, 93 refused the smallest input, 0 failed inside or gave no answer
- **compare** (2027-01-02 04:39, dev builds): 33 of 83 have the functions and fields of the original, as far as its schemas and source say

"perhaps" is read from the original's source by pattern and may be wrong. Descriptions, `null`, titles and undeclared errors are only counted, with two examples.

Nothing found: acp, ui-runtime.

## The same in many workers

Said once here, and not again below: most come from a type that they share.

- field missing, 55, in provider-anthropic, provider-claude-code, provider-deepseek, provider-kimi, provider-llamacpp, provider-openai, provider-openai-codex, provider-opencode-go, provider-sarvam, provider-xai, provider-zai:
  - provider::*::count_tokens request.messages[]<assistant>.content[]<audio>.data (required)
  - provider::*::count_tokens request.messages[]<assistant>.content[]<audio>.mime (required)
  - provider::*::count_tokens request.messages[]<assistant>.content[]<document>.data (required)
  - provider::*::count_tokens request.messages[]<assistant>.content[]<document>.mime (required)
  - provider::*::count_tokens request.messages[]<assistant>.content[]<document>.name
  - provider::*::count_tokens request.messages[]<assistant>.content[]<file>.attachment_id (required)
  - and 49 more
- field missing, 68, in provider-anthropic, provider-claude-code, provider-command-code, provider-deepseek, provider-gemini, provider-github-copilot, provider-kimi, provider-llamacpp, provider-openai, provider-openai-codex, provider-opencode-go, provider-openrouter, provider-sarvam, provider-xai, provider-zai:
  - provider::*::stream request.cache_intent.surface_digest (required)
  - provider::*::stream request.messages[]<assistant>.content[]<audio>.data (required)
  - provider::*::stream request.messages[]<assistant>.content[]<audio>.mime (required)
  - provider::*::stream request.messages[]<assistant>.content[]<document>.data (required)
  - provider::*::stream request.messages[]<assistant>.content[]<document>.mime (required)
  - provider::*::stream request.messages[]<assistant>.content[]<document>.name
  - and 62 more
- field missing, 1, in provider-anthropic, provider-command-code, provider-deepseek, provider-github-copilot, provider-kimi, provider-llamacpp, provider-openai, provider-openai-codex, provider-opencode-go, provider-openrouter, provider-sarvam, provider-xai, provider-zai:
  - provider::*::stream request.model_meta.reasoning_efforts[].description
- field missing, 1, in provider-command-code, provider-deepseek, provider-gemini, provider-github-copilot, provider-kimi, provider-llamacpp, provider-openai, provider-openai-codex, provider-opencode-go, provider-openrouter, provider-sarvam, provider-xai, provider-zai:
  - provider::*::stream request.model_meta.speeds[].pricing.tiers
- type differs, 1, in provider-anthropic, provider-claude-code, provider-command-code, provider-deepseek, provider-gemini, provider-github-copilot, provider-kimi, provider-llamacpp, provider-openai, provider-openai-codex, provider-opencode-go, provider-openrouter, provider-sarvam, provider-xai, provider-zai:
  - provider::*::stream request.cache_intent: object is any
- values differ, 1, in provider-anthropic, provider-claude-code, provider-command-code, provider-deepseek, provider-gemini, provider-github-copilot, provider-kimi, provider-llamacpp, provider-openai, provider-openai-codex, provider-opencode-go, provider-openrouter, provider-sarvam, provider-xai, provider-zai:
  - provider::*::stream request.writer_ref.direction: -"read", -"write"
- looser or tighter without harm, 1, in provider-anthropic, provider-claude-code, provider-deepseek, provider-kimi, provider-llamacpp, provider-openai, provider-openai-codex, provider-opencode-go, provider-sarvam, provider-xai, provider-zai:
  - provider::*::count_tokens request.messages[]<function_result>.details: required is optional
- looser or tighter without harm, 1, in provider-anthropic, provider-claude-code, provider-command-code, provider-deepseek, provider-gemini, provider-github-copilot, provider-kimi, provider-llamacpp, provider-openai, provider-openai-codex, provider-opencode-go, provider-openrouter, provider-sarvam, provider-xai, provider-zai:
  - provider::*::stream request.messages[]<function_result>.details: required is optional
- looser or tighter without harm, 1, in provider-command-code, provider-deepseek, provider-github-copilot, provider-kimi, provider-llamacpp, provider-openai, provider-openai-codex, provider-opencode-go, provider-openrouter, provider-sarvam, provider-xai, provider-zai:
  - provider::*::stream request.model_meta.context_window: required is optional

## harness

- does not check:
  - harness/src/observers.iii:434: 'to' is a function of this worker / | observe(id, ON_POST_TURN_FN, to: v.function_id, args: v.args, news: observer_news) / fix: 'observe(id, source, to: heard)', with 'fn heard(answer: Json) { .. }'
- function missing, 3:
  - harness::link-card (golden)
  - harness::metrics (golden) (its README names this function)
  - harness::needs-you::on-approval (harness/src/needs_you/approvals.rs:25)
- function missing, perhaps, 9:
  - harness::limits (harness/src/limits/mod.rs:42)
  - harness::on-generation-request (harness/src/clients/generation_capture.rs:459)
  - harness::on-generation-response (harness/src/clients/generation_capture.rs:460)
  - harness::on-synthetic-memory-receipt (harness/src/clients/generation_capture.rs:390)
  - harness::side-chat (harness/src/side_chat/consult/judge.rs:33)
  - harness::side-chat::judge (harness/src/side_chat/consult/judge.rs:31)
  - harness::state::compare-and-set (harness/src/state.rs:75)
  - harness::state::get (harness/src/state.rs:73)
  - harness::state::list (harness/src/state.rs:74)
- field missing, 28:
  - harness::ask request.on_expiry.answer
  - harness::ask response.on_expiry.answer
  - harness::ask::answer response.on_expiry.answer
  - harness::ask::dismiss response.on_expiry.answer
  - harness::ask::list response.entries[].on_expiry.answer
  - harness::ask::open request.request.on_expiry.answer
  - harness::ask::open response.on_expiry.answer
  - harness::ask::relay response.on_expiry.answer
  - harness::ask::withdraw response.on_expiry.answer
  - harness::function::call response.pending_timeout_ms (its README names this function)
  - harness::handoff::render response.omitted.count (required)
  - harness::handoff::render response.omitted.from_entry_id (required)
  - and 16 more
- required differs, 4:
  - harness::chat-settings::get response.default_model: required is optional
  - harness::chat-settings::set response.settings.default_model: required is optional
  - harness::function::call response.content[]<function_call>.arguments: required is optional (its README names this function)
  - harness::function::resolve request.fs_scope.grants: optional is required
- type differs, 100:
  - harness::ask request.on_expiry: object/string is any
  - harness::ask response.held_message: object is any
  - harness::ask response.on_expiry: object/string is any
  - harness::ask response.permission: object is any
  - harness::ask response.terminal: object is any
  - harness::ask response.trust: object is any
  - harness::ask::answer response.held_message: object is any
  - harness::ask::answer response.on_expiry: object/string is any
  - harness::ask::answer response.permission: object is any
  - harness::ask::answer response.terminal: object is any
  - harness::ask::answer response.trust: object is any
  - harness::ask::dismiss response.held_message: object is any
  - and 88 more
- values differ, 19:
  - harness::ask request.on_expiry: -"block"
  - harness::ask response.on_expiry: -"block"
  - harness::ask::answer response.on_expiry: -"block"
  - harness::ask::dismiss response.on_expiry: -"block"
  - harness::ask::list response.entries[].on_expiry: -"block"
  - harness::ask::open request.request.on_expiry: -"block"
  - harness::ask::open response.on_expiry: -"block"
  - harness::ask::relay response.on_expiry: -"block"
  - harness::ask::withdraw request.reason: -"answered_in_terminal", -"expired", -"hook_gone", -"other", -"turn_stopped"
  - harness::ask::withdraw response.on_expiry: -"block"
  - harness::hook::on-pre-generate request.generate.expose: +"agent_call", +"native"
  - harness::hook::on-pre-generate response.generate.expose: +"agent_call", +"native"
  - and 7 more
- looser or tighter without harm, 49:
  - harness::accounts::pin request.account: required is optional
  - harness::budget::get response.cost_usd.remaining: optional is required
  - harness::budget::get response.cost_usd.total: optional is required
  - harness::budget::get response.tokens.remaining: optional is required
  - harness::budget::get response.tokens.total: optional is required
  - harness::budget::raise response.cost_usd.remaining: optional is required
  - harness::budget::raise response.cost_usd.total: optional is required
  - harness::budget::raise response.tokens.remaining: optional is required
  - harness::budget::raise response.tokens.total: optional is required
  - harness::chat-settings::get response.autocompact: optional is required
  - harness::chat-settings::get response.claude_code: optional is required
  - harness::chat-settings::get response.titles: optional is required
  - and 37 more
- field added, 33:
  - harness::ask request.questions[].free_text
  - harness::ask response.questions[].free_text
  - harness::ask::answer response.questions[].free_text
  - harness::ask::dismiss response.questions[].free_text
  - harness::ask::list response.entries[].questions[].free_text
  - harness::ask::open request.request.questions[].free_text
  - harness::ask::open response.questions[].free_text
  - harness::ask::relay response.questions[].free_text
  - harness::ask::withdraw response.questions[].free_text
  - harness::on-ask request.questions[].free_text
  - harness::on-ask response.questions[].free_text
  - harness::on-ask-settled request.questions[].free_text
  - and 21 more
- function added, 2:
  - harness::read-pipe (its README names this function)
  - harness::sweep_on_tick
- description differs, 289:
  - harness::accounts::list response.harnesses[].accounts[].state: "An account's state, the first that applies." is ""
  - harness::accounts::list response.harnesses[].accounts[].usage.windows[]: "One window. The headline bars are 'five_hour' and 'week' with no 'mode" is ""
  - and 287 more
- null differs, 868:
  - harness::accounts::list request.harness: may be null before
  - harness::accounts::list response.harnesses[].accounts[].email: may be null before
  - and 866 more
- title differs, 614:
  - harness::accounts::dismiss request: "DismissRequest" is "accounts_dismiss input"
  - harness::accounts::dismiss response: "Empty" is ""
  - and 612 more
- note:
  - it does not check now, so its interface may be older than its source: what is missing here may be there

## sentinel

- does not check:
  - sentinel/src/redact.iii:240: Pattern has no 'places(..)' / | pattern.pattern() ?> { Some(p) => joined(t, p.places(t).filter(m => m.end > m.start).map(m => { from: m.start, to: m.end, written: mark }), prose, true), None => [] } / fix: declare it, or use what is there: 'fits'
- field missing, 52:
  - sentinel::ingest request<log> (required)
  - sentinel::ingest request<promote> (required)
  - sentinel::ingest request<settle> (required)
  - sentinel::ingest request<trace> (required)
  - sentinel::on-log request.activation_id (required)
  - sentinel::on-log request.caller
  - sentinel::on-log request.duration_ms (required)
  - sentinel::on-log request.error
  - sentinel::on-log request.function_id (required)
  - sentinel::on-log request.input
  - sentinel::on-log request.invocation_id (required)
  - sentinel::on-log request.metadata
  - and 40 more
- type differs, 3:
  - sentinel::on-config-change request: object is any (its README names this function)
  - sentinel::on-config-change response: object is any (its README names this function)
  - sentinel::on-schedule request.output: object is any
- looser or tighter without harm, 8:
  - sentinel::status response.ingest.cut_from_traces: optional is required
  - sentinel::status response.ingest.dropped_unqueued: optional is required
  - sentinel::status response.ingest.evidence_left_out: optional is required
  - sentinel::status response.ingest.lost_total: optional is required
  - sentinel::status response.ingest.tick_backlog: optional is required
  - sentinel::status response.stored.groups_same_as_another: optional is required
  - sentinel::status response.stored: optional is required
  - sentinel::trace::get response.trace: optional is required
- field added, 4:
  - sentinel::ingest request.kind (required)
  - sentinel::ingest request.log
  - sentinel::ingest request.occurrence_id
  - sentinel::ingest request.trace_id (required)
- description differs, 57:
  - sentinel::diagnoses::list response.diagnoses[].diagnosis.root_cause.evidence[]: "One thing the agent is pointing at, and why it matters." is ""
  - sentinel::diagnoses::list response.diagnoses[]: "A recorded diagnosis with its provenance." is ""
  - and 55 more
- null differs, 214:
  - sentinel::diagnoses::list request.limit: may be null before
  - sentinel::diagnoses::list request.offset: may be null before
  - and 212 more
- title differs, 175:
  - sentinel::diagnoses::list request.limit: "" is "Count"
  - sentinel::diagnoses::list request.offset: "" is "Count"
  - and 173 more
- note:
  - it does not check now, so its interface may be older than its source: what is missing here may be there

## iii-cloud

- does not check:
  - iii-cloud/src/programs.iii:81: String has no 'yaml(..)' / | fn compose_of(root: String, path: String): Json? = if is_confined(path) { text_of(join_path(root, path)).then(t => t.yaml()).filter(j => j.get("containers") != None || j.get("cloud") != None) } else { None } / fix: declare it, or use what is there: 'date', 'take', 'time', 'byte', 'bytes', 'chars', 'code', 'hmac', ..
- function missing, 33:
  - iii-cloud::agent::answer (golden)
  - iii-cloud::agent::feed (golden)
  - iii-cloud::agent::send (golden)
  - iii-cloud::alerts (golden)
  - iii-cloud::alerts::dismiss (golden)
  - iii-cloud::auto::cancel (golden)
  - iii-cloud::auto::fill (golden)
  - iii-cloud::auto::restart (golden)
  - iii-cloud::auto::retry (golden)
  - iii-cloud::auto::rollback (golden)
  - iii-cloud::auto::set (golden)
  - iii-cloud::check::cancel (golden)
  - and 21 more
- function missing, perhaps, 6:
  - iii-cloud::auto::deploy (golden)
  - iii-cloud::logs::follow (golden)
  - iii-cloud::native-ui (iii-cloud/src/power.rs:331)
  - iii-cloud::on- (iii-cloud/src/power.rs:379)
  - iii-cloud::stream::follow (golden)
  - iii-cloud::ui-content (iii-cloud/src/power.rs:330)
- field missing, 4:
  - iii-cloud::connect request<api_key> (required)
  - iii-cloud::connect request<browser> (required)
  - iii-cloud::status response.handoff_brief
  - iii-cloud::status response.production[] (required)
- values differ, 2:
  - iii-cloud::api request.method: -"DELETE", -"GET", -"PATCH", -"POST", -"PUT"
  - iii-cloud::api::write request.method: -"DELETE", -"GET", -"PATCH", -"POST", -"PUT"
- error code missing, perhaps, 42:
  - AGENT_BUSY
  - ALREADY_BOUND
  - ASK_THE_PERSON
  - CHAT_CANT_ACT
  - CHAT_UNSUPPORTED
  - CHECK_FIRST
  - CONFIG_CHANGED
  - CONFIG_DRAFT_PENDING
  - CONFIG_FOLDER_MISSING
  - CONFIG_FOLDER_REFUSED
  - CONFIRM_AGAIN
  - ENGINE_CALL_FAILED
  - and 30 more
- looser or tighter without harm, 61:
  - iii-cloud::check::get request.id: required is optional
  - iii-cloud::project::create response.cloud_projects[].slug: optional is required
  - iii-cloud::project::create response.project.checkout.branches: optional is required
  - iii-cloud::project::create response.project.cloud_project.slug: optional is required
  - iii-cloud::project::create response.project.cloud_projects: optional is required
  - iii-cloud::project::create response.project.cloud_projects[].slug: optional is required
  - iii-cloud::project::create response.project.importable.manifests[].has_cloud_block: optional is required
  - iii-cloud::project::create response.project.other_cloud_projects: optional is required
  - iii-cloud::project::create_environment request.name: required is optional
  - iii-cloud::project::create_environment response.cloud_projects[].slug: optional is required
  - iii-cloud::project::create_environment response.project.checkout.branches: optional is required
  - iii-cloud::project::create_environment response.project.cloud_project.slug: optional is required
  - and 49 more
- field added, 6:
  - iii-cloud::check::get request.check_id
  - iii-cloud::connect request.environment_id
  - iii-cloud::connect request.method (required)
  - iii-cloud::connect request.secret
  - iii-cloud::connect request.team_id
  - iii-cloud::project::create_environment request.environment_name
- description differs, 59:
  - iii-cloud::api response.hidden: "Of an environment's variables, configuration or log, read by an agent:" is "Of an environment's variables, configuration or log, read by an agent:"
  - iii-cloud::api: "Read any iii cloud route as the person (GET only); temporary credentials are ref" is "Read any iii cloud route as the person (GET only); temporary credentials are ref"
  - and 57 more
- null differs, 501:
  - iii-cloud::api request.body: may not be null before
  - iii-cloud::api request.query: may not be null before
  - and 499 more
- title differs, 340:
  - iii-cloud::api request: "ApiRequest" is "api input"
  - iii-cloud::api response: "ApiResponse" is "ApiAnswer"
  - and 338 more
- note:
  - it does not check now, so its interface may be older than its source: what is missing here may be there

## browser

- does not check:
  - browser/src/parsing.iii:204: Pattern has no 'places(..)' / | return p.places(text).flat_map(m => if m.groups.is_empty() { [m.text] } else { m.groups.map(g => g.or("")) }).map(t => resolved_strictly(t)) / fix: declare it, or use what is there: 'fits'
- function missing, 2:
  - browser::stream::answer (golden)
  - browser::stream::renew (golden)
- function missing, perhaps, 2:
  - browser::stream::start (golden)
  - browser::stream::stop (golden)
- field missing, 10:
  - browser::crawl response.items[] (required)
  - browser::css response.result[] (required)
  - browser::dynamic-fetch response.captured_xhr[] (required)
  - browser::fetch response.captured_xhr[] (required)
  - browser::find request.tag[] (required)
  - browser::find-similar response.items[] (required)
  - browser::regex response.result[] (required)
  - browser::session-fetch response.captured_xhr[] (required)
  - browser::stealthy-fetch response.captured_xhr[] (required)
  - browser::xpath response.result[] (required)
- required differs:
  - browser::navigate response.download.refused: required is optional
- type differs, 21:
  - browser::auto-fetch response.extracted: object is any
  - browser::auto-fetch response.metadata: object is any
  - browser::crawl request.stream_name: string is any
  - browser::crawl response.stream.group_id: string is any
  - browser::crawl response.stream.name: string is any
  - browser::crawl::items response.items[].item: object is any
  - browser::css response.result: array/string is any
  - browser::dynamic-fetch request.cookies: object is any
  - browser::dynamic-fetch response.extracted: object is any
  - browser::dynamic-fetch response.metadata: object is any
  - browser::extract response.extracted: object is any
  - browser::fetch response.extracted: object is any
  - and 9 more
- values differ, 4:
  - browser::map response.stopped: +"budget", +"done", +"limit", +"max_bytes", +"max_sitemaps", +"max_time"
  - browser::session-list response.sessions[].type: +"dynamic", +"http", +"stealthy"
  - browser::session-open response.type: +"dynamic", +"http", +"stealthy"
  - browser::to-markdown response.format: +"html", +"markdown", +"text"
- looser or tighter without harm, 86:
  - browser::auto-fetch response.tier: optional is required
  - browser::crawl response.crawl.dropped_events: optional is required
  - browser::crawl response.crawl.function_id: optional is required
  - browser::crawl response.crawl.id: optional is required
  - browser::crawl response.crawl.items_function: optional is required
  - browser::crawl response.crawl.retained: optional is required
  - browser::crawl response.crawl: optional is required
  - browser::crawl response.items: optional is required
  - browser::crawl response.stats.crawled: optional is required
  - browser::crawl response.stats.errors: optional is required
  - browser::crawl response.stats.items: optional is required
  - browser::crawl response.stats.stopped: optional is required
  - and 74 more
- field added, 81:
  - browser::auto-fetch response.cookies{} (required)
  - browser::auto-fetch response.headers{} (required)
  - browser::crawl request.group_id
  - browser::crawl request.headless
  - browser::crawl request.network_idle
  - browser::crawl request.proxy
  - browser::crawl request.real_chrome
  - browser::crawl request.solve_cloudflare
  - browser::crawl request.timeout
  - browser::crawl request.useragent
  - browser::crawl request.wait_selector
  - browser::crawl::items response.stats.crawled (required)
  - and 69 more
- description differs, 26:
  - browser::chromium::install request.force: "Download even when a Chromium is already found (a system one, or the s" is "Download even when a Chromium is already found (a system one, or the s"
  - browser::chromium::status response.install: "Whether 'browser::chromium::install' can download a Chromium here." is ""
  - and 24 more
- null differs, 180:
  - browser::act request.button: may be null before
  - browser::act request.click_count: may be null before
  - and 178 more
- title differs, 217:
  - browser::act request.click_count: "" is "Count"
  - browser::act request: "ActInput" is "act input"
  - and 215 more
- note:
  - it does not check now, so its interface may be older than its source: what is missing here may be there

## workflow

- does not check:
  - workflow/src/gate.iii:199: nobody has a function 'harness::hook::on-pre-call' / | with harness::hook::on-pre-call = (x: Int) => null / fix: declare it, or use what is there: 'session::on-created', 'canvas::board::read', 'canvas::notes::read', 'hermes::on-config-change', 'memory::recall', 'session::on-deleted', 'ade::compose::inspect', 'browser::dom::read', ..
- function missing, 3:
  - workflow::objective::raise (workflow/src/functions/objective.rs:11)
  - workflow::on-config-change (workflow/src/configuration.rs:43) (its README names this function)
  - workflow::on-run-completed (workflow/src/events.rs:21)
- function missing, perhaps, 15:
  - workflow::advance (workflow/src/functions/advance.rs:14)
  - workflow::inject-guidance (workflow/src/functions/inject_guidance.rs:16)
  - workflow::inject-result-contract (workflow/src/functions/inject_result_contract.rs:22)
  - workflow::list (workflow/src/functions/list.rs:15)
  - workflow::node-result (workflow/src/functions/mod.rs:317)
  - workflow::pause (workflow/src/functions/control.rs:13)
  - workflow::resume (workflow/src/functions/control.rs:14)
  - workflow::skip (workflow/src/functions/control.rs:15)
  - workflow::stamp-reply (workflow/src/functions/stamp_reply.rs:26)
  - workflow::start (workflow/src/functions/mod.rs:252) (its README names this function)
  - workflow::status (workflow/src/functions/mod.rs:299)
  - workflow::stop (workflow/src/functions/mod.rs:333)
  - and 3 more
- description differs, 2:
  - ::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - ::ui-content: "Serve the workflow worker's injected console UI assets (the target of its ade::u" is not in the original's source
- note:
  - it does not check now, so its interface may be older than its source: what is missing here may be there

## whatsapp

- does not check:
  - whatsapp/src/flowdoor.iii:41: Bytes has no 'decrypt_rsa(..)'; did you mean 'encrypt_rsa'? / | const key = locked.decrypt_rsa(c.flow_private_key) ?> { Ok(Some(k)) if k.len() == 16 => k, _ => { return None } } / fix: write 'encrypt_rsa'
- function missing, perhaps, 4:
  - whatsapp::cloud::groups::messages (whatsapp/assets/page.js:11)
  - whatsapp::cloud::messages (whatsapp/assets/page.js:11)
  - whatsapp::cloud::messages::send_ (whatsapp/cloud_media.go:715)
  - whatsapp::messages (whatsapp/assets/page.js:11)
- field added, 20:
  - whatsapp::cloud::flows::endpoint request.request_body.access_key: no such word in the original's source
  - whatsapp::cloud::flows::endpoint request.request_body.channel_id: no such word in the original's source
  - whatsapp::cloud::flows::endpoint request.request_body.direction: no such word in the original's source
  - whatsapp::cloud::templates::create request.allow_category_change: no such word in the original's source
  - whatsapp::cloud::templates::create request.cta_url_link_tracking_opted_out: no such word in the original's source
  - whatsapp::cloud::templates::update request.allow_category_change: no such word in the original's source
  - whatsapp::cloud::templates::update request.cta_url_link_tracking_opted_out: no such word in the original's source
  - whatsapp::cloud::webhook::receive request.request_body.access_key: no such word in the original's source
  - whatsapp::cloud::webhook::receive request.request_body.channel_id: no such word in the original's source
  - whatsapp::cloud::webhook::receive request.request_body.direction: no such word in the original's source
  - whatsapp::contacts::check response[].business_error.backoff: no such word in the original's source
  - whatsapp::contacts::check response[].contact_error.backoff: no such word in the original's source
  - and 8 more
- description differs, 242:
  - whatsapp::calls::reject: "Request rejection using the call ID, peer and creator from an incoming call even" is not in the original's source
  - whatsapp::chats::archive: "Archive a chat with an optional synchronized message range." is not in the original's source
  - and 240 more
- note:
  - it does not check now, so its interface may be older than its source: what is missing here may be there

## acp-client

- does not check:
  - acp-client/src/uploads.iii:301: this is { offset: Int, data: String, attachment: { name: String, size: Int, sha256: String } } where Option<{ attachment: AttachmentMeta, data: Option<String>, offset: Option<Int> }> is needed / | with session::get-attachment = (attachment_id: String) => ({ offset: 0, data: "QUJD", attachment: { name: "r.txt", size: 3, sha256: "h" } }) / fix: b
- description differs, 8:
  - acp-client::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - acp-client::sign_in::cancel: "End a sign-in and stop its agent. Fails for now." is not in the original's source
  - and 6 more
- note:
  - it does not check now, so its interface may be older than its source: what is missing here may be there

## control-plane

- does not check:
  - control-plane/src/whole.iii:8: 'ProjectView' has no field 'odd'; did you mean 'id'? / | with kanban::project::list = () => { projects: [{ id: "p", name: "Project", repos: ["o/r"], odd: 1 }] } / fix: write 'id'
- function added:
  - control-plane::on-config-change
- description differs, 5:
  - control-plane::availability-updated: "Looks whether the GitHub worker is there." is not in the original's source
  - control-plane::config-updated: "Takes the settings over, which are there already when this runs." is not in the original's source (its README names this function)
  - and 3 more
- note:
  - it does not check now, so its interface may be older than its source: what is missing here may be there

## memory

- does not check:
  - memory/src/seams.iii:57: this is String where Option<TicketDetail> is needed / | kanban::on-change { ticket: "summary" } ~> memory::on-ticket-changed / fix: give a value of the type Option<TicketDetail>
- looser or tighter without harm, 67:
  - memory::bank::create response.bank.description: optional is required
  - memory::bank::create response.bank.entities_over_link: optional is required
  - memory::bank::create response.bank.entities_over_pool: optional is required
  - memory::bank::create response.bank.largest_entity: optional is required
  - memory::bank::create response.bank.largest_entity_memories: optional is required
  - memory::bank::create response.bank.vectors: optional is required
  - memory::bank::list response.banks[].description: optional is required
  - memory::bank::list response.banks[].entities_over_link: optional is required
  - memory::bank::list response.banks[].entities_over_pool: optional is required
  - memory::bank::list response.banks[].largest_entity: optional is required
  - memory::bank::list response.banks[].largest_entity_memories: optional is required
  - memory::bank::list response.banks[].vectors: optional is required
  - and 55 more
- description differs, 44:
  - memory::bank::create response.bank: "Summary row for 'memory::bank::list' and the console page." is ""
  - memory::bank::list response.banks[]: "Summary row for 'memory::bank::list' and the console page." is ""
  - and 42 more
- null differs, 183:
  - memory::bank::create request.description: may be null before
  - memory::bank::list response.embedding.provider: may be null before
  - and 181 more
- title differs, 51:
  - memory::bank::create request: "BankCreateRequest" is "bank_create input"
  - memory::bank::delete request: "BankDeleteRequest" is "bank_delete input"
  - and 49 more
- note:
  - it does not check now, so its interface may be older than its source: what is missing here may be there

## home

- ended, 2:
  - code -11: home: 20 functions, 2 observers
  - killed by signal 11: home: 20 functions, 2 observers
- function missing, perhaps, 2:
  - home::state::compare-and-set (home/src/records.rs:176)
  - home::state::get (home/src/records.rs:159) (its README names this function)

## tmux

- loses its connection:
  - 1 times while all started
- field missing:
  - tmux::sessions::list response.sessions[].windows[].panes[].claude
- type differs, 21:
  - tmux::accounts::add response: object is any
  - tmux::accounts::credential response: object is any
  - tmux::accounts::dismiss response: object is any
  - tmux::accounts::global response: object is any
  - tmux::accounts::list response: object is any
  - tmux::accounts::login_cancel response: object is any
  - tmux::accounts::login_code response: object is any
  - tmux::accounts::login_start request.browser: string is any
  - tmux::accounts::login_start response: object is any
  - tmux::accounts::move_idle response: object is any
  - tmux::accounts::remove response: object is any
  - tmux::accounts::rules request.at: string is any
  - and 9 more
- values differ, 3:
  - tmux::accounts::login_start request.browser: -"host", -"none"
  - tmux::accounts::rules request.at: -"limit", -"week_80", -"week_90"
  - tmux::accounts::rules request.mode: -"off", -"suggest", -"switch"
- error code missing, perhaps, 4:
  - III_CLAUDE_ACCOUNTS_DIR
  - III_CLAUDE_HOME
  - III_CLAUDE_OAUTH_URL
  - III_CLAUDE_USAGE_URL
- looser or tighter without harm, 3:
  - tmux::sessions::list response.sessions[].windows[].panes[].agent.subagents: optional is required
  - tmux::sessions::list response.tmux.installable: optional is required
  - tmux::status response.installable: optional is required
- description differs, 9:
  - tmux::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - tmux::panes::split request.remain_on_exit: "Keep the new pane once its program ends, shown dead, so tmux::panes::r" is "Keep the new pane once its program ends, shown dead, so tmux::panes::r"
  - and 7 more
- null differs, 38:
  - tmux::accounts::add request.shared: may be null before
  - tmux::accounts::login_code request.code: may be null before
  - and 36 more
- title differs, 73:
  - tmux::accounts::add request: "AddAccountInput" is "accounts_add input"
  - tmux::accounts::credential request: "CredentialInput" is "accounts_credential input"
  - and 71 more

## ade

- loses its connection:
  - 1 times while all started
- description differs, 3:
  - ade::configuration-id: "Returns this ADE instance's configuration entry ID, without its value." is not in the original's source
  - ade::on-config-change: "Internal: re-apply the ADE HTTP port, data directory and injectable-UI toggles w" is not in the original's source
  - and 1 more

## provider-claude-code

- function missing, 22:
  - claude-code::accounts::stop-holders (golden)
  - claude-code::accounts::switch-now (golden)
  - claude-code::background::list (golden)
  - claude-code::background::on-changed (golden)
  - claude-code::background::read (golden)
  - claude-code::background::stop (golden)
  - claude-code::harness::answer (golden)
  - claude-code::harness::cancel (golden)
  - claude-code::harness::commands (golden)
  - claude-code::harness::describe (golden)
  - claude-code::harness::models (golden) (its README names this function)
  - claude-code::harness::steer (golden)
  - and 10 more
- function missing, perhaps, 3:
  - claude-code::Agent (provider-claude-code/src/cli/mirror.rs:816)
  - claude-code::Task (provider-claude-code/src/cli/mirror.rs:816)
  - claude-code::tool (provider-claude-code/src/cli/mirror.rs:418)
- field missing, 6:
  - provider::claude-code::stream request.model_meta.context_window (required)
  - provider::claude-code::stream request.model_meta.reasoning_efforts
  - provider::claude-code::stream request.model_meta.speeds[].pricing
  - provider::claude-code::stream request.model_meta.supports_structured_output
  - provider::claude-code::stream request.response_format.schema
  - provider::claude-code::stream request.response_format.type (required)
- type differs:
  - provider::claude-code::stream request.response_format: object is any
- error code missing, perhaps:
  - not_found
- only in the catalog, 5:
  - claude-code::harness::commands
  - claude-code::harness::models (its README names this function)
  - claude-code::inbox::get (its README names this function)
  - claude-code::inbox::set
  - claude-code::terminal::needs (its README names this function)
- function added:
  - provider::claude-code::on-config-change
- description differs, 58:
  - provider::claude-code::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::claude-code::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 56 more
- null differs, 32:
  - provider::claude-code::auth::status response.email: may be null before
  - provider::claude-code::auth::status response.organization: may be null before
  - and 30 more
- title differs, 20:
  - provider::claude-code::abort request: "ProviderAbortRequest" is "abort input"
  - provider::claude-code::abort response: "ProviderAbortResponse" is ""
  - and 18 more

## voice

- function missing, 17:
  - voice::call::cut (voice/src/functions/call.rs:40)
  - voice::call::start (voice/src/functions/call.rs:24)
  - voice::call::stop (voice/src/functions/call.rs:45)
  - voice::choices::cancel (voice/src/functions/choices.rs:52)
  - voice::choices::check (voice/src/functions/choices.rs:48)
  - voice::choices::list (voice/src/functions/choices.rs:38)
  - voice::choices::remove (voice/src/functions/choices.rs:56)
  - voice::choices::set (voice/src/functions/choices.rs:43)
  - voice::doctor (voice/src/functions/doctor.rs:13) (its README names this function)
  - voice::on-call (voice/src/events.rs:29) (its README names this function)
  - voice::on-hotkey (voice/src/events.rs:31) (its README names this function)
  - voice::setup::detect_language (voice/src/functions/setup.rs:11) (its README names this function)
  - and 5 more
- function missing, perhaps, 8:
  - voice::call::deliver (voice/src/call/driver.rs:35)
  - voice::call::push (voice/src/functions/call.rs:34)
  - voice::on-options-change (voice/src/functions/choices.rs:60)
  - voice::on-worker-change (voice/src/functions/mod.rs:233)
  - voice::talk::deliver (voice/src/talk/driver.rs:39)
  - voice::talk::hush (voice/src/functions/talk.rs:54)
  - voice::talk::push (voice/src/functions/talk.rs:46)
  - voice::talk::stop (voice/src/functions/talk.rs:59)
- description differs, 2:
  - voice::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - voice::ui-content: "Serve the injected voice UI assets (mic chip, read-aloud summary, page, palette)" is not in the original's source

## mcp-client

- function missing, 11:
  - mcp-client::login::cancel (mcp-client/src/functions.rs:35)
  - mcp-client::login::sign-out (mcp-client/src/functions.rs:36)
  - mcp-client::login::start (mcp-client/src/functions.rs:33)
  - mcp-client::managed::binding (mcp-client/src/functions.rs:21)
  - mcp-client::managed::invoke (mcp-client/src/functions.rs:22)
  - mcp-client::managed::list (mcp-client/src/functions.rs:25)
  - mcp-client::managed::put (mcp-client/src/functions.rs:23)
  - mcp-client::managed::remove (mcp-client/src/functions.rs:24)
  - mcp-client::process::logs (mcp-client/src/functions.rs:29)
  - mcp-client::servers::approve (mcp-client/src/functions.rs:27)
  - mcp-client::servers::reconnect (mcp-client/src/functions.rs:28)
- function missing, perhaps, 3:
  - mcp-client::login::complete (mcp-client/src/functions.rs:34)
  - mcp-client::oauth-callback (mcp-client/src/functions.rs:37)
  - mcp-client::on-secret-change (mcp-client/src/functions.rs:32)
- error code missing, perhaps, 3:
  - LINEAR_TEST_CLIENT_ID
  - LINEAR_TEST_CLIENT_SECRET
  - LINEAR_TEST_TEAM
- description differs, 2:
  - mcp-client::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - mcp-client::ui-content: "Serve the mcp-client worker's injected console UI assets (the target of its ade:" is not in the original's source

## mcp-server

- function missing, 2:
  - mcp-server::handler (mcp-server/src/functions/mod.rs:33)
  - mcp-server::observed (mcp-server/src/functions/mod.rs:34)
- function missing, perhaps:
  - mcp-server::on-http-reload (mcp-server/src/functions/mod.rs:39)

## storage

- function missing:
  - storage::on-secret-change (storage/src/configuration.rs:62) (its README names this function)
- function missing, perhaps, 2:
  - storage::gcs (storage/src/backend/gcs.rs:151)
  - storage::r2 (storage/src/backend/r2.rs:35)
- description differs, 7:
  - storage::abortMultipartUpload: "Give a multipart upload up. Its parts are removed." is not in the original's source
  - storage::completeMultipartUpload: "Make the parts of a multipart upload the object. It never replaces one that is t" is not in the original's source
  - and 5 more

## openwiki

- function missing, 2:
  - openwiki::on-turn-completed (openwiki/src/index.mjs:1391) (its README names this function)
  - openwiki::on-turn-started (openwiki/src/index.mjs:1409) (its README names this function)
- description differs, 2:
  - openwiki::cron::refresh-due: "Cron: refresh every wiki whose auto-refresh interval has elapsed. Whichever sche" is not in the original's source
  - openwiki::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## rbac-proxy

- function missing:
  - rbac-proxy::session (rbac-proxy/src/interceptor.rs:1709)
- description differs:
  - rbac-proxy::on-config-change: "Runs after configuration::on-updated" is not in the original's source (its README names this function)
- title differs, 3:
  - rbac-proxy::status request: "StatusInput" is "status input"
  - rbac-proxy::status response.auth: "" is "AuthMode"
  - and 1 more

## cron

- function missing, perhaps, 3:
  - cron::state::compare-and-set (cron/src/records.rs:211)
  - cron::state::get (cron/src/records.rs:192)
  - cron::state::list (cron/src/records.rs:135)
- values differ, 8:
  - cron::schedules::create response.schedule.description<weekly>.days[]: -"Fri", -"Mon", -"Sat", -"Sun", -"Thu", -"Tue", -"Wed"
  - cron::schedules::get response.schedule.description<weekly>.days[]: -"Fri", -"Mon", -"Sat", -"Sun", -"Thu", -"Tue", -"Wed"
  - cron::schedules::list response.schedules[].description<weekly>.days[]: -"Fri", -"Mon", -"Sat", -"Sun", -"Thu", -"Tue", -"Wed"
  - cron::schedules::pause response.schedule.description<weekly>.days[]: -"Fri", -"Mon", -"Sat", -"Sun", -"Thu", -"Tue", -"Wed"
  - cron::schedules::preview response.description<weekly>.days[]: -"Fri", -"Mon", -"Sat", -"Sun", -"Thu", -"Tue", -"Wed"
  - cron::schedules::resume response.schedule.description<weekly>.days[]: -"Fri", -"Mon", -"Sat", -"Sun", -"Thu", -"Tue", -"Wed"
  - cron::schedules::skip response.schedule.description<weekly>.days[]: -"Fri", -"Mon", -"Sat", -"Sun", -"Thu", -"Tue", -"Wed"
  - cron::schedules::update response.schedule.description<weekly>.days[]: -"Fri", -"Mon", -"Sat", -"Sun", -"Thu", -"Tue", -"Wed"
- error code missing, perhaps:
  - INVALID_ARGS
- looser or tighter without harm, 10:
  - cron::runs::list response.hours[].failed: optional is required
  - cron::runs::list response.hours[].ok: optional is required
  - cron::runs::list response.hours[].skipped: optional is required
  - cron::runs::list response.hours[].took_ms: optional is required
  - cron::runs::list response.totals.blocked: optional is required
  - cron::runs::list response.totals.failed: optional is required
  - cron::runs::list response.totals.interrupted: optional is required
  - cron::runs::list response.totals.missed: optional is required
  - cron::runs::list response.totals.ok: optional is required
  - cron::runs::list response.totals.skipped: optional is required
- field added, 4:
  - cron::schedules::delete request.authority
  - cron::schedules::pause request.authority
  - cron::schedules::resume request.authority
  - cron::schedules::skip request.authority
- description differs, 126:
  - cron::on-run request.run: "A run as its event tells it, to whoever observes: when it was, and how" is ""
  - cron::on-run response.run: "A run as its event tells it, to whoever observes: when it was, and how" is ""
  - and 124 more
- null differs, 432:
  - cron::on-run request.run.count: may be null before
  - cron::on-run request.run.scheduled_at: may be null before
  - and 430 more
- title differs, 146:
  - cron::on-run request.run.status: "" is "RunStatus"
  - cron::on-run request: "RunEvent" is "on_run input"
  - and 144 more

## code-runner

- function missing, perhaps, 9:
  - code-runner::capacity (code-runner/src/error.rs:48)
  - code-runner::engine (code-runner/src/error.rs:52) (its README names this function)
  - code-runner::expired (code-runner/src/error.rs:47)
  - code-runner::handler_error (code-runner/src/error.rs:50)
  - code-runner::invalid_request (code-runner/src/error.rs:43)
  - code-runner::js (crates/node-core/src/ops.rs:214)
  - code-runner::resource_exhausted (code-runner/src/error.rs:51)
  - code-runner::runtime_not_found (code-runner/src/error.rs:45)
  - code-runner::timeout (code-runner/src/error.rs:49)
- function added:
  - code-runner::guest (its README names this function)
- description differs, 4:
  - code-runner::inject-guidance response.mutations: "The harness applies 'system_prompt' only when the key is present, so '" is ""
  - code-runner::on-config-change: "Runs after configuration::on-updated" is not in the original's source (its README names this function)
  - and 2 more
- null differs, 10:
  - code-runner::inject-guidance response.mutations.system_prompt: may be null before
  - code-runner::register_function request.description: may be null before
  - and 8 more
- title differs, 12:
  - code-runner::inject-guidance request: "PreGenerateEvent" is "inject_guidance input"
  - code-runner::inject-guidance response: "PreGenerateResponse" is ""
  - and 10 more

## sandbox-code-runner

- function missing, perhaps, 7:
  - sandbox-code-runner::capacity (sandbox-code-runner/src/error.rs:44)
  - sandbox-code-runner::engine (sandbox-code-runner/src/error.rs:47) (its README names this function)
  - sandbox-code-runner::expired (sandbox-code-runner/src/error.rs:43)
  - sandbox-code-runner::handler_error (sandbox-code-runner/src/error.rs:46)
  - sandbox-code-runner::invalid_request (sandbox-code-runner/src/error.rs:39)
  - sandbox-code-runner::runtime_not_found (sandbox-code-runner/src/error.rs:41)
  - sandbox-code-runner::timeout (sandbox-code-runner/src/error.rs:45)
- description differs, 5:
  - sandbox-code-runner::inject-guidance response.mutations: "The harness applies 'system_prompt' only when the key is present, so '" is "" (its README names this function)
  - sandbox-code-runner::list_runtimes response.runtimes[]: "One live runtime, exactly as this worker tracks it." is ""
  - and 3 more
- null differs, 11:
  - sandbox-code-runner::inject-guidance response.mutations.system_prompt: may be null before (its README names this function)
  - sandbox-code-runner::list_runtimes response.runtimes[].vm_gone: may be null before
  - and 9 more
- title differs, 16:
  - sandbox-code-runner::inject-guidance request: "PreGenerateEvent" is "inject_guidance input" (its README names this function)
  - sandbox-code-runner::inject-guidance response: "PreGenerateResponse" is "" (its README names this function)
  - and 14 more

## iii-directory

- function missing, perhaps, 2:
  - directory::engine::functions::list (iii-directory/src/functions/skills.rs:946)
  - directory::engine::workers::info (iii-directory/src/functions/skills.rs:947)
- field missing, 3:
  - directory::pre-generate request.generate.tools[].description (required)
  - directory::pre-generate request.generate.tools[].namespaces
  - directory::pre-generate request.generate.tools[].parameters (required)
- values differ:
  - directory::pre-generate request.generate.expose: -"agent_call", -"native", -"other"
- error code missing, perhaps, 3:
  - claude_marker_not_updated
  - claude_skill_invalid
  - claude_skill_shared_remove
- only in the catalog:
  - directory::hint-preview
- function added:
  - directory::ui_content
- description differs, 7:
  - directory::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - directory::pre-generate request.generate.tools[]: "One catalog entry: the contract fields search runs on." is ""
  - and 5 more
- null differs, 7:
  - directory::pre-generate response.annotations.directory.data.reason: may be null before
  - directory::pre-generate response.mutations: may be null before
  - and 5 more
- title differs, 15:
  - directory::on-functions-change request: "OnFunctionsChangeEvent" is "on_functions_change input"
  - directory::on-functions-change response: "AckResponse" is ""
  - and 13 more

## codex

- function missing, perhaps, 4:
  - codex::apply_patch (codex/src/map.rs:14)
  - codex::item (codex/src/map.rs:17)
  - codex::shell (codex/src/map.rs:13)
  - codex::web_search (codex/src/map.rs:15)
- description differs:
  - codex::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## provider-openai-codex

- function missing, perhaps, 2:
  - provider::openai-codex (provider-openai-codex/src/accounts.rs:41)
  - provider::openai-codex::accounts::home (provider-openai-codex/src/accounts/home.rs:23)
- field missing, 2:
  - provider::openai-codex::stream request.response_format
  - provider::openai-codex::stream request.system_sections
- error code missing, perhaps:
  - in_use
- function added:
  - provider::openai-codex::provider-openai-codex::ui-content (its README names this function)
- description differs, 55:
  - provider::openai-codex::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::openai-codex::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 53 more
- null differs, 66:
  - provider::openai-codex::auth::status response.account_id: may be null before
  - provider::openai-codex::auth::status response.email: may be null before
  - and 64 more
- title differs, 44:
  - provider::openai-codex::abort request: "ProviderAbortRequest" is "abort input"
  - provider::openai-codex::abort response: "ProviderAbortResponse" is ""
  - and 42 more

## claude-code

- function missing, perhaps, 2:
  - claude-code::unknown (claude-code/src/run.ts:610)
  - claude::tool (claude-code/src/terminal/activity.ts:72)
- description differs, 3:
  - claude::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - claude::start: "Start a Claude Code turn and return immediately with {session_id, turn_id}; obse" is not in the original's source
  - and 1 more

## database

- function missing, perhaps:
  - database::on-secret-change (database/src/configuration.rs:292) (its README names this function)
- error code missing, perhaps:
  - INVALID_ARGS
- description differs, 2:
  - database::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - database::ui-content: "Serve the database worker's injected console UI assets (the target of its ade::u" is not in the original's source

## judge

- function missing, perhaps:
  - judge::status (crates/judge-contract/src/lib.rs:27)
- description differs, 2:
  - judge::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - judge::ui-content: "Serve the judge worker's injected console UI assets (the target of its ade::ui::" is not in the original's source

## pi

- function missing, perhaps:
  - pi::tool (pi/src/map.ts:43)
- description differs:
  - pi::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## slack

- field missing, 27:
  - slack::on-message-added request.entry_id (required)
  - slack::on-message-added request.message
  - slack::on-message-added request.session_id (required)
  - slack::on-message-updated request.entry_id (required)
  - slack::on-message-updated request.message (required)
  - slack::on-message-updated request.revision (required)
  - slack::on-message-updated request.session_id (required)
  - slack::on-pending-created request.access_request
  - slack::on-pending-created request.arguments_excerpt
  - slack::on-pending-created request.function_call_id (required)
  - slack::on-pending-created request.function_id (required)
  - slack::on-pending-created request.implicit_namespace
  - and 15 more
- type differs, 41:
  - slack::assistant::set-status response: object is any
  - slack::assistant::set-suggested-prompts response: object is any
  - slack::assistant::set-title response: object is any
  - slack::auth::test response: object is any
  - slack::bookmarks::add response: object is any
  - slack::call response: object is any (its README names this function)
  - slack::chat::delete response: object is any
  - slack::chat::get-permalink response: object is any
  - slack::chat::post-ephemeral response: object is any
  - slack::chat::post-message response: object is any
  - slack::chat::schedule-message response: object is any
  - slack::chat::update response: object is any
  - and 29 more
- looser or tighter without harm, 6:
  - slack::usage response.people[].cost_usd: optional is required
  - slack::usage response.people[].tokens: optional is required
  - slack::usage response.people[].turns: optional is required
  - slack::usage response.total.cost_usd: optional is required
  - slack::usage response.total.tokens: optional is required
  - slack::usage response.total.turns: optional is required
- field added, 79:
  - slack::assistant::set-status request.icon_emoji
  - slack::assistant::set-status request.icon_url
  - slack::assistant::set-status request.loading_messages
  - slack::assistant::set-status request.username
  - slack::bookmarks::add request.access_level
  - slack::bookmarks::add request.emoji
  - slack::bookmarks::add request.entity_id
  - slack::bookmarks::add request.parent_id
  - slack::chat::post-ephemeral request.as_user
  - slack::chat::post-ephemeral request.attachments
  - slack::chat::post-ephemeral request.icon_emoji
  - slack::chat::post-ephemeral request.icon_url
  - and 67 more
- function added, 2:
  - slack::hand_in_click
  - slack::hand_in_event
- description differs, 98:
  - slack::assistant::set-status request.use_user_token: "Send with the configured user token ('xoxp-') and act as that person i" is "Send with the configured user token ('xoxp-') and act as that person i"
  - slack::assistant::set-status: "Set status." is "Set the assistant-thread status (the thinking indicator)."
  - and 96 more
- null differs, 137:
  - slack::assistant::set-status request.workspace: may be null before
  - slack::assistant::set-suggested-prompts request.title: may be null before
  - and 135 more
- title differs, 66:
  - slack::assistant::set-status request: "SetStatusReq" is "assistant_set_status input"
  - slack::assistant::set-suggested-prompts request.prompts[]: "" is "SuggestedPrompt"
  - and 64 more

## session-manager

- field missing, 48:
  - session::attachments::mention::get response.open.context
  - session::attachments::mention::get response.open.page
  - session::attachments::mention::get response.open.url
  - session::get-message response.entry<custom> (required)
  - session::get-message response.entry<message> (required)
  - session::mention::get response.open.context
  - session::mention::get response.open.page
  - session::mention::get response.open.url
  - session::messages response.messages[].message<assistant> (required)
  - session::messages response.messages[].message<custom> (required)
  - session::messages response.messages[].message<function_result> (required)
  - session::messages response.messages[].message<user> (required)
  - and 36 more
- type differs, 2:
  - session::on-config-change request: object is any
  - session::on-config-change response: object is any
- looser or tighter without harm, 4:
  - session::attachments::mention::get response.fields: optional is required
  - session::attachments::mention::get response.open.session: optional is required
  - session::mention::get response.fields: optional is required
  - session::mention::get response.open.session: optional is required
- field added, 196:
  - session::get-message response.entry.custom_type
  - session::get-message response.entry.data
  - session::get-message response.entry.id (required)
  - session::get-message response.entry.kind (required)
  - session::get-message response.entry.message
  - session::get-message response.entry.origin
  - session::get-message response.entry.parent_id
  - session::get-message response.entry.revision
  - session::get-message response.entry.timestamp (required)
  - session::messages response.messages[].message.agent
  - session::messages response.messages[].message.content (required)
  - session::messages response.messages[].message.custom_type
  - and 184 more
- description differs, 140:
  - session::append request.message<assistant>.content[]: "The atomic unit of message content. A message's 'content' is an ordere" is ""
  - session::append request.message<assistant>.content[]<file>: "Reference to an attachment kept in the session's attachment store ('se" is ""
  - and 138 more
- null differs, 345:
  - session::append request.custom.data: may not be null before
  - session::append request.custom: may be null before
  - and 343 more
- title differs, 245:
  - session::append request.custom: "" is "CustomPayload"
  - session::append request.message: "" is "AgentMessage"
  - and 243 more

## eval

- field missing, 27:
  - eval::configure request._caller_worker_id
  - eval::on-turn-completed request.activation_id (required)
  - eval::on-turn-completed request.caller
  - eval::on-turn-completed request.duration_ms (required)
  - eval::on-turn-completed request.error
  - eval::on-turn-completed request.function_id (required)
  - eval::on-turn-completed request.input
  - eval::on-turn-completed request.invocation_id (required)
  - eval::on-turn-completed request.metadata
  - eval::on-turn-completed request.namespace
  - eval::on-turn-completed request.observer_id (required)
  - eval::on-turn-completed request.started_at_ms (required)
  - and 15 more
- type differs, 3:
  - eval::result response.assets.investigation.metrics: object is any
  - eval::result response.assets.snapshot.metrics: object is any
  - eval::start-validation response: object is any (its README names this function)
- description differs, 104:
  - eval::analyze-session request.reanalyze: "Explicitly create another analysis of an already analyzed turn." is "Explicitly create another analysis of an already analyzed turn.. false"
  - eval::attach-validation request.dry_run: "Look both executions up and return the link without saving it." is "Look both executions up and return the link without saving it.. false "
  - and 102 more
- null differs, 543:
  - eval::attach-validation response.link.baseline.assessments: may be null before
  - eval::attach-validation response.link.baseline.availability: may be null before
  - and 541 more
- title differs, 233:
  - eval::analyze-session request: "AnalyzeSessionRequestV1" is "analyze_session input"
  - eval::analyze-session response.status: "" is "EvalStatus"
  - and 231 more

## llm-router

- field missing, 18:
  - router::complete response.message.error_details.resets_at_ms
  - router::complete response.message.error_details.usage_limit
  - router::complete response.message.error_details.window
  - router::count_tokens request.messages[]<assistant>.error_details.resets_at_ms
  - router::count_tokens request.messages[]<assistant>.error_details.usage_limit
  - router::count_tokens request.messages[]<assistant>.error_details.window
  - router::models::budget response.model.inputs{} (required)
  - router::models::budget response.model.thinking_budgets{} (required)
  - router::models::get response.model.inputs{} (required)
  - router::models::get response.model.thinking_budgets{} (required)
  - router::models::list response.models[].inputs{} (required)
  - router::models::list response.models[].thinking_budgets{} (required)
  - and 6 more
- type differs, 8:
  - router::complete response.message.error_details: object is any
  - router::count_tokens request.messages[]<assistant>.error_details: object is any
  - router::models::budget response.model.inputs: object is any
  - router::models::get response.model.inputs: object is any
  - router::models::list response.models[].inputs: object is any
  - router::models::reconcile request.models[].inputs: object is any
  - router::provider::register request.defaults: object is any
  - router::provider::register request.models[].inputs: object is any
- values differ:
  - router::chat request.writer_ref.direction: -"read", -"write" (its README names this function)
- looser or tighter without harm, 4:
  - router::chat response.error.error_details.usage_limit: optional is required (its README names this function)
  - router::provider::check response.checks: optional is required
  - router::talk response.confirmed: optional is required
  - router::voices::list response.voices[].languages: optional is required
- field added, 30:
  - router::models::budget response.model.thinking_budgets.high
  - router::models::budget response.model.thinking_budgets.low
  - router::models::budget response.model.thinking_budgets.medium
  - router::models::budget response.model.thinking_budgets.minimal
  - router::models::budget response.model.thinking_budgets.off
  - router::models::budget response.model.thinking_budgets.xhigh
  - router::models::get response.model.thinking_budgets.high
  - router::models::get response.model.thinking_budgets.low
  - router::models::get response.model.thinking_budgets.medium
  - router::models::get response.model.thinking_budgets.minimal
  - router::models::get response.model.thinking_budgets.off
  - router::models::get response.model.thinking_budgets.xhigh
  - and 18 more
- function added:
  - router::read_pipe (its README names this function)
- description differs, 155:
  - router::chat request.local_only: "Only call a provider whose locality is 'local', and have it refuse an " is "Only call a provider whose locality is 'local', and have it refuse an " (its README names this function)
  - router::chat request.system_sections[]: "One ordered system-prompt section. 'cache_boundary' marks the end of a" is "" (its README names this function)
  - and 153 more
- null differs, 399:
  - router::chat request.cache_intent: may be null before (its README names this function)
  - router::chat request.max_output_tokens: may be null before (its README names this function)
  - and 397 more
- title differs, 199:
  - router::abort request: "AbortRequest" is "abort input"
  - router::abort response: "AbortResponse" is ""
  - and 197 more
- note:
  - its first start, beside all others, ended with code 1: llm-router::start failed: TIMEOUT: invocation timed out

## approval-gate

- field missing, 24:
  - approval::on-session-deleted request.activation_id (required)
  - approval::on-session-deleted request.caller
  - approval::on-session-deleted request.duration_ms (required)
  - approval::on-session-deleted request.error
  - approval::on-session-deleted request.function_id (required)
  - approval::on-session-deleted request.input
  - approval::on-session-deleted request.invocation_id (required)
  - approval::on-session-deleted request.metadata
  - approval::on-session-deleted request.namespace
  - approval::on-session-deleted request.observer_id (required)
  - approval::on-session-deleted request.started_at_ms (required)
  - approval::on-session-deleted request.status (required)
  - and 12 more
- required differs, 2:
  - approval::on-pending-created request.arguments_excerpt: optional is required
  - approval::on-pending-created request.depth: optional is required
- looser or tighter without harm, 30:
  - approval::add-always-allow response.settings.always_allow: optional is required
  - approval::add-always-allow response.settings.approved_always: optional is required
  - approval::add-always-allow response.settings.mode: optional is required
  - approval::add-always-allow response.settings.mode_set_at: optional is required
  - approval::approve-always response.settings.always_allow: optional is required
  - approval::approve-always response.settings.approved_always: optional is required
  - approval::approve-always response.settings.mode: optional is required
  - approval::approve-always response.settings.mode_set_at: optional is required
  - approval::get-pending response.pending.arguments_excerpt: optional is required
  - approval::get-pending response.pending.depth: optional is required
  - approval::get-settings response.settings.always_allow: optional is required
  - approval::get-settings response.settings.approved_always: optional is required
  - and 18 more
- description differs, 29:
  - approval::add-always-allow response.settings: "The stored per-session record (scope 'approval_settings'). Reads compu" is ""
  - approval::approve-always response.settings: "The stored per-session record (scope 'approval_settings'). Reads compu" is ""
  - and 27 more
- null differs, 91:
  - approval::add-always-allow request.namespace: may be null before
  - approval::add-always-allow response.settings.always_allow[].namespace: may be null before
  - and 89 more
- title differs, 87:
  - approval::add-always-allow request: "AlwaysAllowMutationRequest" is "add_always_allow input"
  - approval::add-always-allow response.settings.always_allow[].granted_by: "" is "GrantedBy"
  - and 85 more

## queue

- field missing, 7:
  - queue::dead response[].cut[].path[] (required)
  - queue::find response.messages[].cut[].path[] (required)
  - queue::on-message args.backoffDelayMs (its README names this function)
  - queue::on-message args.maxRetries (its README names this function)
  - queue::on-message args.queue (its README names this function)
  - queue::replace request.changes[].path[] (required)
  - queue::waiting response.messages[].cut[].path[] (required)
- required differs:
  - queue::on-message args.topic: optional is required (its README names this function)
- type differs, 8:
  - queue::on-config-change request: object is any
  - queue::on-config-change response: object is any
  - queue::on-message args: any/object is object (its README names this function)
  - queue::on-message request: array/boolean/number/object/string is object (its README names this function)
  - queue::on-message response: array/boolean/number/object/string is object (its README names this function)
  - queue::overview response.queues[].config: any is object
  - queue::publish response: object is any
  - queue::stats response.config: any is object
- only in the catalog, 9:
  - engine::queue::dlq_messages
  - engine::queue::dlq_topics
  - engine::queue::enqueue
  - engine::queue::list_topics
  - engine::queue::topic_stats
  - iii::durable::publish
  - iii::queue::discard_message
  - iii::queue::redrive
  - iii::queue::redrive_message
- looser or tighter without harm:
  - queue::overview response.queues[].recent.there_before: optional is required
- field added, 22:
  - queue::on-message request.message (required) (its README names this function)
  - queue::on-message response.message (required) (its README names this function)
  - queue::overview response.queues[].config.backoff_ms
  - queue::overview response.queues[].config.concurrency
  - queue::overview response.queues[].config.max_priority
  - queue::overview response.queues[].config.max_retries
  - queue::overview response.queues[].config.message_group_field
  - queue::overview response.queues[].config.poll_interval_ms
  - queue::overview response.queues[].config.priority_field
  - queue::overview response.queues[].config.redeliver_on_engine_restart
  - queue::overview response.queues[].config.timeout_ms
  - queue::overview response.queues[].config.type
  - and 10 more
- description differs, 40:
  - queue::dead request.limit: "" is "50 when it is left out"
  - queue::dead request.offset: "" is "0 when it is left out"
  - and 38 more
- null differs, 41:
  - queue::dead request.max_bytes: may be null before
  - queue::dead response[].function_id: may be null before
  - and 39 more
- title differs, 53:
  - queue::dead request.max_bytes: "" is "Whole"
  - queue::dead request: "DeadInput" is "dead input"
  - and 51 more

## state

- field missing, 4:
  - state::barrier request.condition_config.expect[]
  - state::claim-namespace request._caller_worker_id
  - state::update request.ops[]<append>.path[] (required)
  - state::update request.ops[]<merge>.path[] (required)
- required differs, 2:
  - state::on-changed request.old_value: optional is required
  - state::on-changed request.order: optional is required
- type differs, 8:
  - state::barrier request.condition_config.expect: array/integer is any
  - state::delete response: array/boolean/number/object/string is any
  - state::get response: array/boolean/number/object/string is any
  - state::list response: array/boolean/number/object/string is array
  - state::on-config-change request: object is any
  - state::on-config-change response: object is any
  - state::update request.ops[]<append>.path: array/string is any
  - state::update request.ops[]<merge>.path: array/string is any
- only in the catalog, 9:
  - cron::state::compare-and-set
  - cron::state::get
  - cron::state::list
  - harness::state::compare-and-set
  - harness::state::get
  - harness::state::list
  - home::state::compare-and-set
  - home::state::get
  - home::state::list
- looser or tighter without harm, 6:
  - state::entries response.order: optional is required
  - state::on-changed response.old_value: optional is required
  - state::on-changed response.order: optional is required
  - state::set response.old_value: optional is required
  - state::update response.errors[].doc_url: optional is required
  - state::update response.old_value: optional is required
- description differs, 40:
  - state::barrier request.condition_config.id: "Barrier identity. Two observers sharing an id share the barrier — that" is "Barrier identity. Two observers sharing an id share the barrier: that "
  - state::claim-namespace response.functions: "The accessor ids now serving this namespace." is "The functions that now reach them."
  - and 38 more
- null differs, 25:
  - state::barrier request.condition_config.carry: may be null before
  - state::barrier request.condition_config.key_from: may be null before
  - and 23 more
- title differs, 32:
  - state::barrier request.condition_config: "" is "BarrierConfig"
  - state::barrier request: "BarrierInput" is "barrier input"
  - and 30 more

## tailscale

- field missing, 13:
  - tailscale::prefs::set request.accept_dns
  - tailscale::prefs::set request.accept_routes
  - tailscale::prefs::set request.advertise_connector
  - tailscale::prefs::set request.advertise_exit_node
  - tailscale::prefs::set request.advertise_routes
  - tailscale::prefs::set request.auto_update
  - tailscale::prefs::set request.exit_node_allow_lan_access
  - tailscale::prefs::set request.hostname
  - tailscale::prefs::set request.report_posture
  - tailscale::prefs::set request.shields_up
  - tailscale::prefs::set request.ssh
  - tailscale::prefs::set request.update_check
  - and 1 more
- field added:
  - tailscale::prefs::set request.input (required)
- description differs, 21:
  - tailscale::bugreport request.diagnose: "Run additional in-depth checks." is "Run additional in-depth checks.. false when it is left out"
  - tailscale::devices::authorize request.authorized: "'true' authorizes; 'false' takes authorization away." is "'true' authorizes; 'false' takes authorization away.. true when it is "
  - and 19 more
- null differs, 9:
  - tailscale::bugreport request.note: may be null before
  - tailscale::devices::list request.tag: may be null before
  - and 7 more
- title differs, 119:
  - tailscale::accounts::list request: "EmptyInput" is "accounts_list input"
  - tailscale::accounts::list response.accounts[]: "" is "Account"
  - and 117 more

## context-manager

- field missing, 8:
  - context::assemble response.messages[]<assistant> (required)
  - context::assemble response.messages[]<custom> (required)
  - context::assemble response.messages[]<function_result> (required)
  - context::assemble response.messages[]<user> (required)
  - context::prune response.messages[]<assistant> (required)
  - context::prune response.messages[]<custom> (required)
  - context::prune response.messages[]<function_result> (required)
  - context::prune response.messages[]<user> (required)
- looser or tighter without harm, 3:
  - context::assemble response.compaction.failure.error_details.usage_limit: optional is required
  - context::compact response<overflow>.failure.error_details.usage_limit: optional is required
  - context::count-tokens response.by_role: optional is required
- field added, 34:
  - context::assemble response.messages[].content (required)
  - context::assemble response.messages[].custom_type
  - context::assemble response.messages[].details
  - context::assemble response.messages[].display
  - context::assemble response.messages[].error_kind
  - context::assemble response.messages[].error_message
  - context::assemble response.messages[].function_call_id
  - context::assemble response.messages[].function_id
  - context::assemble response.messages[].is_error
  - context::assemble response.messages[].model
  - context::assemble response.messages[].native_stop_reason
  - context::assemble response.messages[].provider
  - and 22 more
- function added:
  - context::hear-summary (its README names this function)
- description differs, 66:
  - context::assemble request.messages[]: "The canonical transcript message union, discriminated by 'role'." is ""
  - context::assemble request.messages[]<assistant>.content[]: "The atomic unit of message content. A message's 'content' is an ordere" is ""
  - and 64 more
- null differs, 193:
  - context::assemble request.messages: may be null before
  - context::assemble request.messages[]<assistant>.content[]<function_call>.arguments: may not be null before
  - and 191 more
- title differs, 113:
  - context::assemble request.messages[]<assistant>.content[]<file>.size: "" is "Whole"
  - context::assemble request.messages[]<assistant>.content[]<function_result>.content[]: "" is "ContentBlock"
  - and 111 more

## provider-gemini

- field missing, 8:
  - provider::gemini::stream request.messages[]<assistant>.content[]<redacted_thinking>.data (required)
  - provider::gemini::stream request.messages[]<function_result>.content[]<redacted_thinking>.data (required)
  - provider::gemini::stream request.messages[]<user>.content[]<redacted_thinking>.data (required)
  - provider::gemini::stream request.model_meta.context_window (required)
  - provider::gemini::stream request.model_meta.reasoning_efforts
  - provider::gemini::stream request.model_meta.supports_structured_output
  - provider::gemini::stream request.model_meta.supports_thinking_off
  - provider::gemini::stream request.model_meta.supports_xhigh
- description differs, 36:
  - provider::gemini::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::gemini::stream request.cache_intent: "" is "What the caller wants kept. Google keeps what starts the same by itsel"
  - and 34 more
- null differs, 23:
  - provider::gemini::stream request.cache_intent: may be null before
  - provider::gemini::stream request.max_output_tokens: may be null before
  - and 21 more
- title differs, 13:
  - provider::gemini::abort request: "ProviderAbortRequest" is "abort input"
  - provider::gemini::abort response: "ProviderAbortResponse" is ""
  - and 11 more

## provider-anthropic

- field missing, 3:
  - provider::anthropic::stream request.model_meta.context_window (required)
  - provider::anthropic::stream request.model_meta.speeds[].pricing
  - provider::anthropic::stream request.model_meta.supports_structured_output
- error code missing, perhaps:
  - III_WS_URL
- description differs, 58:
  - provider::anthropic::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::anthropic::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 56 more
- null differs, 30:
  - provider::anthropic::count_tokens request.messages[]<assistant>.content[]<function_result>.is_error: may be null before
  - provider::anthropic::count_tokens request.messages[]<assistant>.content[]<thinking>.signature: may be null before
  - and 28 more
- title differs, 19:
  - provider::anthropic::abort request: "ProviderAbortRequest" is "abort input"
  - provider::anthropic::abort response: "ProviderAbortResponse" is ""
  - and 17 more

## github

- required differs, 24:
  - github::issue::close response.unchanged: required is optional
  - github::issue::comment response.unchanged: required is optional
  - github::issue::create response.unchanged: required is optional
  - github::issue::edit response.unchanged: required is optional
  - github::issue::reopen response.unchanged: required is optional
  - github::item response.talk[].commits: required is optional
  - github::item response.talk[].cut: required is optional
  - github::item response.talk[].threads: required is optional
  - github::item response.talk[].threads[].comments[].cut: required is optional
  - github::pr::comment response.unchanged: required is optional
  - github::pr::create response.unchanged: required is optional
  - github::pr::disable-auto-merge response.unchanged: required is optional
  - and 12 more
- field added, 2:
  - github::webhooks::receive request.request_body.access_key: no such word in the original's source
  - github::webhooks::receive request.request_body.channel_id: no such word in the original's source
- function added:
  - github::hand_in
- description differs, 101:
  - github::item response.can: "What the signed-in person may do to it." is ""
  - github::item response.card.assignees[]: "Somebody on GitHub." is ""
  - and 99 more
- null differs, 145:
  - github::api request.fields: may be null before
  - github::api request.jq: may be null before
  - and 143 more
- title differs, 132:
  - github::api request: "ApiRequest" is "api input"
  - github::branch::create request: "BranchRequest" is "branch_create input"
  - and 130 more

## provider-elevenlabs

- required differs, 2:
  - provider::elevenlabs::voices response.more: required is optional
  - provider::elevenlabs::voices response.searched: required is optional
- values differ:
  - provider::elevenlabs::transcribe_live request.partials.direction: -"write" (its README names this function)
- looser or tighter without harm:
  - provider::elevenlabs::check response.checks: optional is required
- description differs, 7:
  - provider::elevenlabs::accents response.accents[]: "A country whose accent can be asked for." is ""
  - provider::elevenlabs::check response.checks[]: "One thing a key may or may not do." is ""
  - and 5 more
- null differs, 46:
  - provider::elevenlabs::check request.spend: may be null before
  - provider::elevenlabs::check response.checks[].how: may be null before
  - and 44 more
- title differs, 23:
  - provider::elevenlabs::accents request: "AccentsRequest" is "accents input"
  - provider::elevenlabs::accents response: "AccentsResponse" is ""
  - and 21 more

## http

- type differs, 2:
  - http::on-config-change request: object is any (its README names this function)
  - http::on-config-change response: object is any (its README names this function)
- description differs, 3:
  - http::on-config-change: "Internal: reload http configuration from the authoritative store on change." is "Runs after configuration::on-updated" (its README names this function)
  - http::on-request response.body: "The body parsed as JSON; 'null' when it is empty, not JSON, or over th" is "" (its README names this function)
  - and 1 more
- null differs, 6:
  - http::status response.host: may be null before (its README names this function)
  - http::status response.last_reload_error: may be null before (its README names this function)
  - and 4 more
- title differs, 11:
  - http::configuration-id request: "ConfigurationIdentityRequest" is "configuration_id input"
  - http::configuration-id response: "ConfigurationIdentityResponse" is ""
  - and 9 more

## provider-openai

- values differ, 2:
  - provider::openai::talk request.input.direction: -"read"
  - provider::openai::talk request.output.direction: -"write"
- looser or tighter without harm:
  - provider::openai::talk response.confirmed: optional is required
- function added:
  - provider::openai::provider-openai::ui-content
- description differs, 58:
  - provider::openai::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::openai::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 56 more
- null differs, 69:
  - provider::openai::count_tokens request.messages[]<assistant>.content[]<function_result>.is_error: may be null before
  - provider::openai::count_tokens request.messages[]<assistant>.content[]<thinking>.signature: may be null before
  - and 67 more
- title differs, 41:
  - provider::openai::abort request: "ProviderAbortRequest" is "abort input"
  - provider::openai::abort response: "ProviderAbortResponse" is ""
  - and 39 more

## email

- error code missing, perhaps, 2:
  - E621
  - E699
- description differs, 2:
  - email::move: "Move an email to another folder, e.g. archive or trash. Payload: { account, fold" is not in the original's source
  - email::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## hermes

- error code missing, perhaps, 5:
  - CreateContainerConfigError
  - ERROR
  - ErrImagePull
  - Error
  - UnexpectedAdmissionError
- function added:
  - hermes::on-config-change

## provider-antigravity

- error code missing, perhaps:
  - RUST_LOG
- field added, 7:
  - provider-antigravity::provider::antigravity::stream request.cache_intent: no such word in the original's source
  - provider-antigravity::provider::antigravity::stream request.model_meta: no such word in the original's source
  - provider-antigravity::provider::antigravity::stream request.provider_options: no such word in the original's source
  - provider-antigravity::provider::antigravity::stream request.system_sections: no such word in the original's source
  - provider-antigravity::provider::antigravity::stream request.writer_ref.access_key: no such word in the original's source
  - provider-antigravity::provider::antigravity::stream request.writer_ref.channel_id: no such word in the original's source
  - provider-antigravity::provider::antigravity::stream request.writer_ref.direction: no such word in the original's source
- function added, 13:
  - provider-antigravity::provider-antigravity::ui-content
  - provider-antigravity::provider::antigravity::accounts::add
  - provider-antigravity::provider::antigravity::accounts::describe
  - provider-antigravity::provider::antigravity::accounts::list
  - provider-antigravity::provider::antigravity::accounts::on-changed
  - provider-antigravity::provider::antigravity::accounts::remove
  - provider-antigravity::provider::antigravity::accounts::set_default
  - provider-antigravity::provider::antigravity::accounts::sign_in::cancel
  - provider-antigravity::provider::antigravity::accounts::sign_in::input
  - provider-antigravity::provider::antigravity::accounts::sign_in::start
  - provider-antigravity::provider::antigravity::accounts::sign_in::status
  - provider-antigravity::provider::antigravity::accounts::update
  - and 1 more
- description differs, 6:
  - provider-antigravity::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - provider-antigravity::provider::antigravity::abort: "Cancel an in-flight Antigravity (CLI) turn." is not in the original's source
  - and 4 more

## bridge

- only in the catalog, 2:
  - bridge.invoke
  - bridge.invoke_async
- description differs:
  - bridge::on-config-change: "Runs after configuration::on-updated" is not in the original's source (its README names this function)

## cursor

- only in the catalog, 4:
  - provider::cursor::abort
  - provider::cursor::on_router_ready
  - provider::cursor::refresh_models
  - provider::cursor::stream
- description differs:
  - cursor::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## canvas

- looser or tighter without harm, 2:
  - canvas::find response.canvases[].boards[].h: optional is required
  - canvas::find response.canvases[].boards[].w: optional is required
- description differs, 81:
  - canvas::agents response.conversations[].busy: "It is answering something now." is ""
  - canvas::agents response.harnesses[].accounts[].default: "The one a new conversation gets when none is chosen." is ""
  - and 79 more
- null differs, 370:
  - canvas::agents request.canvas_id: may be null before
  - canvas::agents request.session_id: may be null before
  - and 368 more
- title differs, 224:
  - canvas::agents request: "AgentsRequest" is "agents input"
  - canvas::agents response.conversations[]: "" is "Conversation"
  - and 222 more

## system

- function added:
  - system::on-config-change

## devin

- description differs:
  - devin::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## document

- description differs, 4:
  - document::extract-assets request.include_bytes: "Include the base64 payload. Set 'false' to inventory a document — what" is "Include the base64 payload. Set 'false' to inventory a document — what" (its README names this function)
  - document::extract-assets response.assets[]: "One embedded asset. 'bytes_base64' is absent when the caller asked for" is "" (its README names this function)
  - and 2 more
- null differs, 30:
  - document::detect request.bytes_base64: may be null before (its README names this function)
  - document::detect request.file_name: may be null before (its README names this function)
  - and 28 more
- title differs, 23:
  - document::detect request.fs_scope: "" is "FsScope" (its README names this function)
  - document::detect request: "Request" is "detect input" (its README names this function)
  - and 21 more

## fp

- description differs:
  - fp::on-config-change: "Runs after configuration::on-updated" is not in the original's source (its README names this function)

## grok

- description differs:
  - grok::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## identity

- description differs:
  - identity::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## judge-clef

- description differs, 2:
  - judge-clef::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - judge-clef::ui-content: "Serve the judge-clef worker's injected console UI assets (the target of its ade:" is not in the original's source

## judge-decider

- description differs, 2:
  - judge-decider::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - judge-decider::ui-content: "Serve the judge-decider worker's injected console UI assets (the target of its a" is not in the original's source

## judge-laya

- description differs, 2:
  - judge-laya::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - judge-laya::ui-content: "Serve the judge-laya worker's injected console UI assets (the target of its ade:" is not in the original's source

## judge-openai

- description differs, 2:
  - judge-openai::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - judge-openai::ui-content: "Serve the judge-openai worker's injected console UI assets (the target of its ad" is not in the original's source

## judge-semif

- description differs, 2:
  - judge-semif::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - judge-semif::ui-content: "Serve the judge-semif worker's injected console UI assets (the target of its ade" is not in the original's source

## judge-typesafe

- description differs, 2:
  - judge-typesafe::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - judge-typesafe::ui-content: "Serve the judge-typesafe worker's injected console UI assets (the target of its " is not in the original's source

## kanban

- description differs, 2:
  - kanban::on-config-change: "Runs after configuration::on-updated" is not in the original's source (its README names this function)
  - kanban::ui-content: "Serve the kanban worker's injected console UI assets (the target of its ade::ui:" is not in the original's source

## memory-consolidate

- description differs, 4:
  - memory-consolidate::on-config-change: "Runs after configuration::on-updated" is not in the original's source
  - memory-consolidate::run response.banks[].aliases[]: "One alias pair as reported." is ""
  - and 2 more
- null differs, 3:
  - memory-consolidate::run request.bank: may be null before
  - memory-consolidate::run request.dry_run: may be null before
  - and 1 more
- title differs, 9:
  - memory-consolidate::alias-undo request: "UndoRequest" is "alias_undo input"
  - memory-consolidate::alias-undo response: "UndoResponse" is "Undone"
  - and 7 more

## onboarding

- description differs, 3:
  - learn-iii::progress::get: "Read an operator’s tour progress: per tour, the status of every step and the obs" is not in the original's source (its README names this function)
  - learn-iii::steps::complete: "Mark one tour step complete. Pass 'fired' when an observed event closed it — the" is not in the original's source (its README names this function)
  - and 1 more

## opencode

- description differs:
  - opencode::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## opengantry

- description differs, 3:
  - gantry::middleware: "Checks a call that came through the governed port, and makes it when the lease, " is not in the original's source
  - gantry::on-function-registration: "Accepts a function that somebody registers on the governed port, and keeps the i" is not in the original's source
  - and 1 more

## pdf

- description differs, 13:
  - pdf::classify response.ocr_reasons[]: "Why one page cannot be read without OCR." is ""
  - pdf::extract-items response.items[].kind: "What one item is." is ""
  - and 11 more
- null differs, 34:
  - pdf::classify request.bytes_base64: may be null before
  - pdf::classify request.fs_scope: may be null before
  - and 32 more
- title differs, 21:
  - pdf::classify request.fs_scope: "" is "FsScope"
  - pdf::classify request: "Request" is "classify input"
  - and 19 more

## provider-command-code

- description differs, 33:
  - provider::command-code::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::command-code::stream request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 31 more
- null differs, 27:
  - provider::command-code::stream request.cache_intent: may be null before
  - provider::command-code::stream request.max_output_tokens: may be null before
  - and 25 more
- title differs, 14:
  - provider::command-code::abort request: "ProviderAbortRequest" is "abort input"
  - provider::command-code::abort response: "ProviderAbortResponse" is ""
  - and 12 more

## provider-deepseek

- description differs, 54:
  - provider::deepseek::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::deepseek::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 52 more
- null differs, 37:
  - provider::deepseek::count_tokens request.messages[]<assistant>.content[]<function_result>.is_error: may be null before
  - provider::deepseek::count_tokens request.messages[]<assistant>.content[]<thinking>.signature: may be null before
  - and 35 more
- title differs, 21:
  - provider::deepseek::abort request: "ProviderAbortRequest" is "abort input"
  - provider::deepseek::abort response: "ProviderAbortResponse" is ""
  - and 19 more

## provider-github-copilot

- description differs, 34:
  - provider::github-copilot::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::github-copilot::login::poll response.status: "Outcome of one poll. 'SlowDown' is kept distinct from 'Pending' becaus" is ""
  - and 32 more
- null differs, 31:
  - provider::github-copilot::auth::status response.email: may be null before
  - provider::github-copilot::auth::status response.login: may be null before
  - and 29 more
- title differs, 20:
  - provider::github-copilot::abort request: "ProviderAbortRequest" is "abort input"
  - provider::github-copilot::abort response: "ProviderAbortResponse" is ""
  - and 18 more

## provider-kimi

- description differs, 54:
  - provider::kimi::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::kimi::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 52 more
- null differs, 35:
  - provider::kimi::count_tokens request.messages[]<assistant>.content[]<function_result>.is_error: may be null before
  - provider::kimi::count_tokens request.messages[]<assistant>.content[]<thinking>.signature: may be null before
  - and 33 more
- title differs, 19:
  - provider::kimi::abort request: "ProviderAbortRequest" is "abort input"
  - provider::kimi::abort response: "ProviderAbortResponse" is ""
  - and 17 more

## provider-llamacpp

- description differs, 54:
  - provider::llamacpp::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::llamacpp::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 52 more
- null differs, 38:
  - provider::llamacpp::count_tokens request.messages[]<assistant>.content[]<function_result>.is_error: may be null before
  - provider::llamacpp::count_tokens request.messages[]<assistant>.content[]<thinking>.signature: may be null before
  - and 36 more
- title differs, 23:
  - provider::llamacpp::abort request: "ProviderAbortRequest" is "abort input"
  - provider::llamacpp::abort response: "ProviderAbortResponse" is ""
  - and 21 more

## provider-opencode-go

- description differs, 54:
  - provider::opencode_go::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::opencode_go::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 52 more
- null differs, 37:
  - provider::opencode_go::count_tokens request.messages[]<assistant>.content[]<function_result>.is_error: may be null before
  - provider::opencode_go::count_tokens request.messages[]<assistant>.content[]<thinking>.signature: may be null before
  - and 35 more
- title differs, 21:
  - provider::opencode_go::abort request: "ProviderAbortRequest" is "abort input"
  - provider::opencode_go::abort response: "ProviderAbortResponse" is ""
  - and 19 more

## provider-openrouter

- description differs, 33:
  - provider::openrouter::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::openrouter::stream request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 31 more
- null differs, 27:
  - provider::openrouter::stream request.cache_intent: may be null before
  - provider::openrouter::stream request.max_output_tokens: may be null before
  - and 25 more
- title differs, 14:
  - provider::openrouter::abort request: "ProviderAbortRequest" is "abort input"
  - provider::openrouter::abort response: "ProviderAbortResponse" is ""
  - and 12 more

## provider-sarvam

- description differs, 54:
  - provider::sarvam::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::sarvam::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is "" (its README names this function)
  - and 52 more
- null differs, 48:
  - provider::sarvam::count_tokens request.messages[]<assistant>.content[]<function_result>.is_error: may be null before (its README names this function)
  - provider::sarvam::count_tokens request.messages[]<assistant>.content[]<thinking>.signature: may be null before (its README names this function)
  - and 46 more
- title differs, 24:
  - provider::sarvam::abort request: "ProviderAbortRequest" is "abort input"
  - provider::sarvam::abort response: "ProviderAbortResponse" is ""
  - and 22 more

## provider-xai

- description differs, 56:
  - provider::xai::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::xai::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 54 more
- null differs, 37:
  - provider::xai::count_tokens request.messages[]<assistant>.content[]<function_result>.is_error: may be null before
  - provider::xai::count_tokens request.messages[]<assistant>.content[]<thinking>.signature: may be null before
  - and 35 more
- title differs, 21:
  - provider::xai::abort request: "ProviderAbortRequest" is "abort input"
  - provider::xai::abort response: "ProviderAbortResponse" is ""
  - and 19 more

## provider-zai

- description differs, 54:
  - provider::zai::abort response.aborted: "" is "False when it was over, never there, or stopped before."
  - provider::zai::count_tokens request.messages[]: "The canonical transcript message union. Untagged: the single-variant r" is ""
  - and 52 more
- null differs, 36:
  - provider::zai::count_tokens request.messages[]<assistant>.content[]<function_result>.is_error: may be null before
  - provider::zai::count_tokens request.messages[]<assistant>.content[]<thinking>.signature: may be null before
  - and 34 more
- title differs, 20:
  - provider::zai::abort request: "ProviderAbortRequest" is "abort input"
  - provider::zai::abort response: "ProviderAbortResponse" is ""
  - and 18 more

## secrets

- description differs:
  - secrets::on-config-change: "Runs after configuration::on-updated" is not in the original's source

## tunnel

- description differs:
  - tunnel::on-config-change: "Runs after configuration::on-updated" is not in the original's source (its README names this function)

## web

- description differs, 4:
  - web::fetch: "Fetch a URL over HTTP(S) and return the response as a structured envelope. Use t" is not in the original's source (its README names this function)
  - web::inject-guidance: "Internal pre_generate hook: appends web::fetch usage guidance to the agent syste" is not in the original's source
  - and 2 more
