/** The shapes of `control-plane::*` (ARCHITECTURE §4.2) that the page reads. */

export type RunState = 'starting' | 'reconciling' | 'ready'

export interface Owner {
  type: string
  id?: string | null
}

export interface ActivitySummary {
  id: string
  /** Work started from iii cloud. */
  from_cloud?: boolean
  kind: string
  label: string
  name: string
  provider: string
  project_id: string | null
  parent_id: string | null
  root_id: string | null
  owner: Owner | null
  management: string
  desired_state: string
  observed_state: string
  health: string
  reason: string | null
  capabilities: string[]
  started_at: number | null
  finished_at: number | null
  cpu_percent: number | null
  rss_bytes: number | null
  ports: number[] | null
  attention_count: number
  cp_rev: number
  /** The root's origin: console | chat | slack | telegram | whatsapp | email | kanban | cron | cloud | terminal. */
  started_from?: string | null
  started_from_ref?: string | null
  /** On a schedule a chat made: that chat, also after it ended. */
  chat?: { activity_id: string | null; session_id: string; name: string | null } | null
  /** company | project | activity | shared, on a chat session. */
  chat_scope?: string | null
  /** The deployment its last fix went in and when, once none waits. */
  deployed_as?: { number: number; at: number }
  /** What else uses this one (a dev server's consumers). */
  used_by_count?: number | null
  /** Ports this activity calls. */
  uses_ports?: number[] | null
  /** The one that started it has ended. */
  parent_ended?: boolean | null
  next_run_at?: number | null
  last_seen_at?: number | null
  queue_position?: number | null
  /**
   * What the provider published about the row (ARCHITECTURE-empresa A29): `where: "outside"` on a terminal agent,
   * `port`, `name`, `cwd`, `image`, `compose_project`, `ports`. Absent when the list does not carry it.
   */
  attributes?: Record<string, unknown> | null
  /**
   * What a command asked of it and it did not do, while that holds: until its item in Needs you is dismissed, or it
   * ends. `degraded` without it: it stopped answering.
   */
  did_not?: { action: string; since: number; item_id: string } | null
  /** Its source says it ended with the work undone. */
  unfinished?: boolean
  /** The last sentence of an agent that ended. */
  line?: string | null
}

export interface ListResponse {
  activities: ActivitySummary[]
  cursor: string | null
  cp_rev: number
  status: RunState
}

export interface ProjectRow {
  id: string
  name: string
  color?: string | null
  active_count: number
  attention_count: number
}

/** One of several questions asked at once. */
export interface AskedQuestion {
  header: string
  question: string
  /** None: it takes the person's own words. */
  options?: { label: string; description?: string }[]
  multiple?: boolean
  /** `false` when it takes only its options. */
  free_text?: boolean
}

export interface AttentionAction {
  id: string
  label: string
  style?: string
  input?: { type: string; options?: string[]; multiple?: boolean; /** Of type `questions`: several asked at once, answered together. */ questions?: AskedQuestion[] }
  /** A page this action opens (the tmux pane of a terminal wait). */
  open?: { page_id: string; context?: Record<string, unknown> } | null
}

/** What a fix's sending to GitHub would do: `call.words` is its title. */
export interface Sends {
  /** What can be taken back, in one line. */
  undo: string
  /** In the agent's words, with the files and what was tested. Last, the files it said nothing of. */
  changes: { what?: string; files: { file: string }[]; tested?: 'seen' | 'said' | 'no'; with?: string }[]
  more_files?: number
  repository: string
  branch: string
  message?: string
}

export interface AttentionItem {
  id: string
  activity_id: string | null
  project_id: string | null
  source: string
  /** approval | question | failure | resource_warning | conflict | orphan | action_required */
  kind: string
  /** It waits for the person's answer. The machine's one rule for the number of Needs you: a failure or an orphan is stuck instead. */
  waits?: boolean
  /** info | warning | critical */
  severity: string
  title: string | null
  description: string | null
  subject?: { type: string; value: string } | null
  /** On an approval: what it would do. `words` is one line for the person, null when the machine has none; `cut` when there is more to it than they say. `function_id` is null when it isn't an agent's call. `will_apply`, read one at a time, is all an agent's command would touch; without it, that changed. */
  call?: { function_id: string | null; words: string | null; arguments: string | null; asked_by: string | null; cut?: boolean; will_apply?: PreviewItem[] } | null
  /** What the machine learnt of the request after it came. */
  asked?: { sends?: Sends } | null
  actions: AttentionAction[]
  state: string
  created_at: number | null
  activity_kind?: string | null
  /** The work it is about, when that is one of many of its activity: "Fix #8 · production". */
  name?: string | null
  /** The label stored with the activity, for when it is no longer in the snapshot. */
  activity_label?: string | null
  resolved_at?: number | null
  resolved_by?: { actor?: { id?: string; type?: string }; type?: string; reason?: string; origin?: string; account?: string | null; deployment?: number; /** Every question of it was left to the agent; absent from an older worker. */ left?: boolean } | null
  /** Where the item was also sent (§1.7). */
  deliveries?: Delivery[]
  /** On a message: the kind of risk its brief found. */
  risk?: string | null
}

export interface Delivery {
  channel: string
  /** sent | failed | withdrawn */
  state: string
  at?: number | null
}

export interface AttentionList {
  items: AttentionItem[]
  /** The open items that wait: the number of Needs you. */
  open_count: number
}

export interface StatusResponse {
  state: RunState
  machine_id: string
  providers: number
  activities_active: number
  last_reconcile_at: number | null
}

export interface MachineNumbers {
  cpu_percent: number | null
  memory_used: number | null
  memory_total: number | null
  /** normal | warning | critical */
  pressure: string | null
  sampled_at: number | null
  cpu_count?: number | null
}

/** One conversation, agent or run that spent today; of no project when `project_id` is null. */
export interface Spender {
  activity_id: string
  name: string
  project_id: string | null
  usd: number | null
  tokens: number
}

export interface ProjectUse {
  project_id: string
  active_count: number
  attention_count: number
  cpu_percent: number | null
  rss_bytes: number | null
  cost_today_usd: number | null
  tokens_today: number
}

export interface Listener {
  protocol: string
  address: string
  port: number
  pid: number
  activity_id: string | null
}

export interface Capabilities {
  cpu_monitoring?: boolean
  memory_monitoring?: boolean
  cpu_hard_limit?: boolean
  memory_hard_limit?: boolean
  /** none | partial | full */
  process_grouping?: string
  admission_control?: boolean
  [key: string]: unknown
}

/** What uses 80% of a core or 10% of the memory, in iii or outside it, the heaviest first. */
export interface Heavy {
  activity_id: string
  name: string
  kind: string
  project_id: string | null
  /** cpu | memory */
  why: string
  /** Percent of one core. */
  cpu_percent: number
  rss_bytes: number
  /** Who started a program outside iii; absent when the machine doesn't say. */
  user?: string | null
  capabilities: string[]
}

export interface ResourcesSummary {
  machine: MachineNumbers | null
  by_project: ProjectUse[]
  top: ActivitySummary[]
  ports: Listener[]
  /** `spent`: what spent the most today, the dearest first; absent from an older worker. */
  cost_today: { usd?: number | null; tokens?: number | null; spent?: Spender[]; /** The day's limit of this machine; absent from an older worker. */ limit_usd?: number | null } | null
  capabilities: Capabilities
  /** present | missing */
  system_worker: string
  /** Absent from an older worker. */
  heavy?: Heavy[]
}

export interface Lease {
  lease_id?: string
  activity_id?: string | null
  class?: string | null
  state?: string | null
  position?: number | null
  [key: string]: unknown
}

export interface Policy {
  when: string
  kinds: string[]
  level?: string | null
  do: string
}

export interface PolicyConfig {
  priorities: string[]
  classes: { class: string; kinds: string[]; commands: string[] }[]
  budgets: {
    machine: { reserve_memory_bytes?: number | null; daily_cost_usd?: number | null; max_concurrent?: Record<string, number | null> }
    projects: Record<string, { max_concurrent_agents?: number | null; max_memory_bytes?: number | null; daily_cost_usd?: number | null }>
    kinds: Record<string, { idle_timeout_s?: number | null; max_duration_s?: number | null; max_cost_usd?: number | null }>
  }
  policies: Policy[]
}

export interface PoliciesResponse {
  effective: PolicyConfig
  enforceable: Capabilities
  warnings: string[]
  /** Rules that wait for a limit to be set: not a problem. */
  inactive?: { when: string; action: string; kind: string; reason: string }[]
}

export interface HistoryPage {
  entries: HistoryEntry[]
  cursor: string | null
}

export interface Relation {
  source_id: string
  target_id: string
  relation: string
  origin: string
}

export interface GraphResponse {
  nodes: ActivitySummary[]
  edges: Relation[]
}

export interface ActivityDetail extends Omit<ActivitySummary, 'owner'> {
  owner: Owner | null
  attributes?: Record<string, unknown>
  process?: { pid?: number; start_time?: number } | null
  instance_id?: string | null
  external_id?: string | null
  local_port_targets?: number[]
}

export interface GetResponse {
  activity: ActivityDetail
  relations: Relation[] | { outgoing: Relation[]; incoming: Relation[] }
  attention: { id: string; kind: string | null; severity: string | null; title: string | null }[]
}

export interface ExplainNeighbour {
  activity_id: string
  name: string
  relation: string
}

export interface StopImpact {
  activity_id: string
  name: string
  /** stops_too | loses_target | kept_shared */
  effect: string
}

export interface Explain {
  activity: {
    id: string
    name: string
    label: string
    kind: string
    project: { id: string | null; name?: string | null }
    observed_state: string
    health: string
    started_at: number | null
    running_for_ms: number | null
  }
  initiated_by: { activity_id: string | null; name: string; owner_type: string }
  reason: { code: string; activity_id: string | null; text: string }
  chain: { activity_id: string; name: string; kind: string }[]
  resources: { cpu_percent: number | null; rss_bytes: number | null; ports: number[] | null }
  depends_on: ExplainNeighbour[]
  dependents: ExplainNeighbour[]
  safe_to_stop: boolean
  stop_impact: StopImpact[]
  capabilities: string[]
}

export interface HistoryEntry {
  seq: number
  activity_id: string | null
  at: number | null
  /** state | command | relation_added | … */
  type: string
  from: string | null
  to: string | null
  detail: string | null
}

export interface UsagePoint {
  at: number
  cpu_percent: number | null
  rss_bytes: number | null
}

export interface PreviewItem {
  activity_id: string
  name: string
  label?: string
  kind?: string
  project_id?: string | null
  used_by?: string[]
  /** Who `used_by` is, in the same order when every name may be seen. */
  used_by_names?: string[]
  /** In `stops_with`: what it ends with, by id and by name. */
  with?: string
  with_name?: string
  /** What the action does to it beyond the verb: `deleted` on the Stop of a saved schedule. */
  effect?: string | null
  why?: string
}

export interface Preview {
  preview_id: string
  plan_hash: string
  expires_at: number
  action: string
  target: Record<string, unknown>
  counts: { will_apply: number; stops_with?: number; kept_shared: number; impacted: number; skipped: number }
  will_apply: PreviewItem[]
  /** What has no stop of its own and ends with something of `will_apply`, as the step of a workflow. An older control plane has it in `skipped`. */
  stops_with?: PreviewItem[]
  kept_shared: PreviewItem[]
  impacted: PreviewItem[]
  skipped: PreviewItem[]
  memory_in_use_bytes: number | null
  requires_approval: boolean
}

export interface CommandResult {
  activity_id: string
  /** An older control plane sends none. */
  name?: string | null
  status: string
  reason?: string | null
  message?: string | null
  /** As in the preview: `deleted` when the stop deleted it. */
  effect?: string | null
}

export interface Command {
  command_id: string
  status: string
  action?: string | null
  results: CommandResult[] | null
  attention_id?: string
  /** In place of all the others: the call was refused, and nothing ran. */
  error?: { message?: string }
}

export interface PreviewTarget {
  activity_id?: string
  project_id?: string
  root_id?: string
  selector?: 'unused' | 'background'
}

/** What the page asks the command gateway to preview. */
export interface PreviewRequest {
  action: string
  target: PreviewTarget
  /** What to call the target in the panel title: "Project A", "Shell job". */
  title: string
  /** Where the click was: the question about one thing opens there, in one line. Without it, in the panel. */
  from?: 'row' | 'detail' | 'strip'
  /** What it does, when the caller knows better than the action's own words. */
  note?: string
  /** The word for it, where the action has another name: the stop of a chat's schedule is Remove. */
  as?: 'remove'
}

// --- sharing ---------------------------------------------------------------------

export interface CloudLink {
  /** worker_missing | signed_out | off | linking | linked | offline | removed | error | pending */
  state: string
  machine_id: string | null
  last_push_at: string | null
  error: string | null
  /** machine_removal | history_deletion */
  pending: string[]
  /** The base address of iii cloud, for "Open in iii cloud". */
  url?: string | null
}

export interface SharingProject {
  id: string
  name: string
  shared: boolean
}

export interface Federation {
  sharing: boolean
  machine_id: string
  machine_name: string
  public_key: string | null
  projects: SharingProject[]
  /** off | respond | respond_and_control */
  remote_commands: string
  accept_work: { enabled: boolean; kinds: string[] }
  fleet_budgets: boolean
  history_sync: boolean
  fleet_allowance: FleetAllowance | null
  link: CloudLink
  /** Chat from iii cloud (grant `chat`); absent before the control plane has it. */
  chat?: boolean
  chat_keys?: ChatKey[]
}

export interface ChatKey {
  id: string
  label: string
  created_at: number | null
  blocked_at: number | null
  /** Four groups of four hex digits. */
  fingerprint?: string | null
  last_chat_at?: number | null
}

export interface FleetBudget {
  /** "*" for all projects, else a project name. */
  scope: string
  /** daily_cost_usd | max_concurrent_agents */
  kind: string
  limit: number
  used_elsewhere: number
}

export interface FleetAllowance {
  /** When this machine received it, in ms. */
  received_at?: number | null
  at?: number | string | null
  timezone?: string
  budgets: FleetBudget[]
}

export interface FederationChange {
  sharing?: boolean
  machine_name?: string
  projects?: Record<string, boolean>
  remote_commands?: string
  accept_work?: { enabled?: boolean; all?: boolean; kinds?: string[] }
  fleet_budgets?: boolean
  history_sync?: boolean
  chat?: boolean
  chat_key?: { id: string; blocked: boolean }
  /** By project of the machine: the ids of iii cloud projects to link it to, or to take out. */
  cloud_links?: Record<string, { add?: string[]; remove?: string[] }>
}

/** One row of `commands::list {origin: 'cloud'}`: what came from iii cloud, newest first. */
export interface RemoteRequest {
  command_id: string
  origin: string
  /** attention.respond | commands.preview | commands.execute | work.offer */
  kind: string
  target: string | null
  issued_by: string | null
  issued_at: number | null
  received_at: number | null
  finished_at: number | null
  /** accepted | refused | failed */
  result: string
  status: string
  reason: string | null
  text: string | null
  detail: string | null
  activity_id: string | null
}

export interface DeviceCode {
  user_code: string
  verification_uri: string
  expires_at: string
}

export interface CloudConnection {
  /** signed_out | waiting | connected | … */
  status: string
  device?: DeviceCode | null
  error?: { message?: string } | null
  teams?: { id: string; name: string; slug: string }[]
}

// --- the company view ---------------------------------------------------------------

export interface SummaryCounts {
  advanced: { total: number; by_kind: Record<string, number> }
  stuck: { failed: number; unknown: number; orphan: number; queued: number }
  waiting_on_you: { approval: number; question: number; action_required: number; conflict: number; message?: number }
  running: number
  /** Agent sessions open and quiet at their prompt, out of `running`. */
  idle?: number
  spend: { cost_usd: number | null; input_tokens: number; output_tokens: number; budget_usd?: number | null }
  scheduled?: number
  tickets?: { in_progress: number; no_agent: number }
}

export interface ProjectSummary extends SummaryCounts {
  project_id: string
  name: string
  /** What iii cloud runs of it. Absent without the `iii-cloud` worker; null when it is linked to nothing. */
  cloud?: ProjectCloud | null
  /**
   * With `cloud` null: `no_folder`, `no_git`, `no_commits`, `no_github` or `not_in_iii_cloud`, else the account's
   * `signed_out`, `api_key`, `unreachable` or `error`; null when it isn't known.
   */
  cloud_why?: string | null
  /** With `not_in_iii_cloud`: the folder to put there. Absent on an older server. */
  cloud_folder?: string | null
}

export interface ProjectCloud {
  /** `connected`; `unreachable` when iii cloud didn't answer, `error` when it answered with one: this is what `read_at` knew. */
  account: string
  read_at: string | null
  /** The iii cloud projects it is linked to, the ones the person chose first. Never empty. */
  projects: CloudProject[]
}

export interface CloudProject {
  id: string
  name: string
  team_slug: string
  slug: string
  /** chosen | used | repository */
  how: string
  /** Its production; null when it has none. */
  environment: CloudEnvironment | null
  /** The environment that has a deployment while production has none; null when production has one. Absent on an older server. */
  elsewhere?: CloudEnvironment | null
}

export interface CloudEnvironment {
  id: string
  name: string
  branch: string | null
  url: string | null
  /** active | stopped | deleting */
  status: string
  /** healthy | degraded | down | stopped */
  health: string | null
  /** deployment_waits | deployment_failed | start_failed | crash_loop | included_use_spent */
  needs: { kind: string; count: number }[]
  live: { number: number; at: string | null } | null
  /** The newest deployment, when it isn't the one that is live. */
  latest: { number: number; status: string; stage: string | null } | null
  /** The commits of this machine it doesn't serve; null when they couldn't be counted. */
  not_live: { count: number; on_github: number } | null
}

export interface OtherMachines {
  machines: number
  needing_you: number
  /** What waits on them, added up: the number in iii cloud's bell. Absent on an older server. */
  waiting?: number
  offline?: number
  at?: number | null
}

export type SummaryWindow = 'since_last_look' | 'today' | '7d'

export interface SummaryResponse {
  at: number
  window: { from: number; to: number }
  projects: ProjectSummary[]
  other_work: SummaryCounts
  machine: { running: number; waiting_on_you: number; cost_today_usd: number | null }
  other_machines?: OtherMachines | null
}

export interface AgentProfile {
  id: string
  name?: string
  description?: string
  model?: string
  logo?: string | null
  icon?: string | null
  /** Not one a person picks. */
  hidden?: boolean
}

export interface WorkStartRequest {
  project_id: string
  kind: 'agent.session'
  input: { message: string; title?: string; agent?: string }
  ticket_id?: string
  /** On a schedule instead of now; not with a ticket. */
  when?: { expression: string; timezone: string }
}

/** Work the person started from New work, until they open or dismiss it (`work::started`). */
export interface StartedWork {
  activity_id: string
  external_id: string
  name: string
  kind: string
  project_id: string | null
  observed_state: string
  reason: string | null
  started_at: number
  finished_at: number | null
  /** The agent's last sentence, or the first line of its answer once it ended. */
  line: string | null
  /** Null when nothing was measured. */
  cost_usd: number | null
}

/** What an agent answered, and what it took (`activities::result`); `text` is null while it runs. */
export interface ActivityResult {
  text: string | null
  at: number | null
  took_ms: number | null
  cost_usd: number | null
  input_tokens: number | null
  output_tokens: number | null
}

export interface WorkStartResponse {
  /** The session, or the schedule with `when`. */
  activity_id?: string
  session_id?: string
  command_id?: string
  status?: string
}

export interface ChatOpenResponse {
  session_id: string
  activity_id: string
}

export interface ChatScope {
  scope: string
  project_id?: string | null
  activity_id?: string | null
}

export interface OriginLink {
  started_from: string
  link?: { url?: string; page_id?: string; context?: Record<string, unknown> } | null
}

export interface ChannelRow {
  channel: string
  label: string
  found: boolean
  enabled: boolean
  kinds: string[]
  /** Where the channel sends: the chat, number, address or Slack channel its worker said. */
  sends_to?: { label?: string; since?: number | null } | null
  last_delivery?: { state: string; at: number | null } | null
  /** not_set_up | not_linked | on | off | error | disconnected */
  state?: string
  account?: string | null
  window?: { open: boolean; until?: number | null } | null
  /** The person disconnected it: nothing connects it again but their Connect. */
  awaits_connect?: boolean
  /** Who else asked to receive: those that wait first, the newest first. */
  change_requests?: ChangeRequest[]
}

/** Somebody who asked to receive what a channel sends (D-81). Only the person accepts, in the Console. */
export interface ChangeRequest {
  id: string
  /** The name they gave themselves, with what the channel knows of them: "Bob (@bob)", "#ops". */
  who: string
  /** Their id in the channel: two people may have one name. */
  sender_id: string
  asked_at: number
  /** request: they asked. config: the settings of the channel's worker name another place now. */
  by: string
  /** waiting | refused; a refused one may still be accepted. */
  state: string
}


// --- received messages (ARCHITECTURE-empresa 4.2, A24 to A27, A30) -------------------------

/** Where a message came from, as `started_from` of its thread says. */
export type MessageChannel = 'slack' | 'email' | 'whatsapp' | 'telegram'

/** Who writes the reply on the other side (`ChannelManifest.inbound.sends_as`). */
export type SendsAs = 'person' | 'bot' | 'number'

export interface MessageWhere {
  /** dm | group | channel | email */
  kind: string
  label?: string
}

export interface ThreadMessage {
  id: string
  /** contact | person | agent */
  role: string
  from?: { label?: string } | null
  text: string
  at: number | string | null
  attachments?: { name: string; kind?: string }[]
  /** Where the person answered: channel | console | cloud. */
  by?: string | null
}

export interface MessageProject {
  id: string
  name: string
  /** How it was linked: { by: thread | route | ticket | repo | name | agent, ref? }. */
  how?: { by: string; ref?: string | null } | null
}

export interface MessageChange {
  kind: string
  ref: string
  label: string
  at?: number | string | null
  /** Where it is live; `false` when it isn't up; absent when nobody can tell. */
  live?: { project: string; deployment: number } | false | null
}

/** What iii cloud ran of the project when the message came: a photo, production first. */
export interface MessageCloud {
  project: string
  environment: string
  live: { deployment: number; at?: string | null; changes?: string[] } | null
}

export interface MessageContext {
  running?: { id: string; label: string; state: string }[]
  tickets?: { key: string; title: string; status: string; cited?: boolean }[]
  changes?: MessageChange[]
  cloud?: MessageCloud[]
  /** What could not be read: kanban | github | worktree | cloud. */
  unread?: string[]
}

/** The change a message asks about, when it asks whether something is live. The machine checks it at every reading. */
export interface MessageLive {
  /** What is asked, in a few words of the message's language. */
  about?: string | null
  /** live | moving | not_live | unknown */
  answer: string
  /** The commit it is; its title is somebody's text. */
  commit?: { sha: string; title: string } | null
  project?: string | null
  environment?: string | null
  deployment?: number | null
  at?: string | null
  url?: string | null
  stage?: string | null
  read_at?: string | null
  /** With `unknown` and no commit, what production runs (D-347): not the change that is asked. */
  now?: MessageLiveNow | null
}

export interface MessageLiveNow {
  project: string
  environment: string
  deployment: number
  /** What isn't live, the newest first and three at most, and how many they are; neither when not known. */
  not_live?: string[]
  count?: number
}

export interface MessageBrief {
  /** What the person wants, in one line. */
  wants?: string | null
  /** What matters to answer it. */
  matters?: string | null
  /** What to say back, in the language of the message; on whether something is live, it goes by `live`. */
  reply?: string | null
  facts?: { kind: string; ref: string; label: string }[]
  /** Absent when the message doesn't ask whether something is live, and in the briefs of before. */
  live?: MessageLive | null
  /** What the message seems to try. It warns, and blocks nothing. */
  risk?: { kind: string; reason?: string; quotes?: string[] } | null
}

/** The answer of `control-plane::messages::thread` (A24 + A30). Every field but `messages` may be absent. */
export interface ThreadAnswer {
  thread_id?: string
  channel?: string
  why?: string | null
  from?: { label?: string } | null
  where?: MessageWhere | null
  project?: MessageProject | null
  /** null while it is built. */
  context?: MessageContext | null
  brief?: MessageBrief | null
  /** preparing | ready | failed | skipped */
  brief_state?: string | null
  draft?: string | null
  /** preparing | ready | failed */
  draft_state?: string | null
  reply_as?: SendsAs | null
  item_id?: string | null
  messages: ThreadMessage[]
  cursor?: string | null
  /** What to ask `before` for the messages just above these; null where the conversation begins. An older control plane doesn't say. */
  earlier?: string | null
}

/** One refusal of the channel, as `respond` and `messages::send` return it. */
export type RefusalCode = 'window_closed' | 'no_user_token' | 'not_allowed' | 'channel_failed'
