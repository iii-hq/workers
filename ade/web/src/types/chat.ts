import type { SystemPromptState } from '@/components/chat/system-prompt-selection'
import type { CompactionFacts } from '@/lib/autocompact'
import type { ChatGroup } from '@/lib/chat-groups'
import type { ChatSettled } from '@/lib/chat-settled'
import type { ChatSnooze } from '@/lib/chat-snooze'
import type { LinkReading } from '@/lib/linked-items'
import type { MemoryNote } from '@/lib/memory-note'

/** Composite `provider::<catalog_model_id>` (matches harness models-catalog). */
export const CATALOG_MODEL_KEY_SEP = '::' as const

export type ModelId = string

export interface ModelOption {
  id: ModelId
  label: string
  contextWindow?: number
  supportsThinking?: boolean
  /**
   * Whether the model reads images. `undefined` means the router did not say —
   * an older catalog, or a model it has no row for — and callers treat that as
   * "assume it can" rather than refusing to send a picture on missing metadata.
   */
  supportsVision?: boolean
  /**
   * Whether `off` can switch the model's reasoning off. `true` offers Off,
   * `false` hides it (the model always reasons or the provider has no
   * switch), `undefined` means the router did not say: Off shows disabled.
   */
  supportsThinkingOff?: boolean
  reasoningEfforts?: ReasoningEffortOption[]
  /**
   * Faster inference routes the provider offers for this model beyond
   * standard (`fast`). Absent or empty: the model runs at standard speed only
   * and the picker shows no Speed choice.
   */
  speeds?: SpeedOption[]
}

/** One speed tier a model advertises (`router::models::list` `speeds`). */
export interface SpeedOption {
  speed: string
  /** What the tier trades, in the provider's words. */
  description?: string
}

/**
 * Inference speed. `standard` is the provider's default route; any other
 * value is a tier the model advertises in `ModelOption.speeds` (today only
 * `fast`). The value travels as `provider_options.<provider>.speed`, and the
 * provider maps it onto its own wire field.
 */
export type SpeedLevel = string

export const SPEED_STANDARD: SpeedLevel = 'standard'
export const SPEED_FAST: SpeedLevel = 'fast'
export const DEFAULT_SPEED: SpeedLevel = SPEED_STANDARD

export interface ReasoningEffortOption {
  effort: string
  description?: string
  /** Shown but not selectable: the catalog could not confirm it works. */
  disabled?: boolean
}

/** The level that asks the provider not to reason at all. */
export const THINKING_OFF: ThinkingLevel = 'off'

/** Model-selected reasoning effort. `default` omits every effort override. */
export type ThinkingLevel = string

/** Compatibility choices for providers that only advertise a thinking flag. */
export const THINKING_LEVELS: ThinkingLevel[] = [
  'default',
  'minimal',
  'low',
  'medium',
  'high',
  'xhigh',
]

export const DEFAULT_THINKING_LEVEL: ThinkingLevel = 'default'

/**
 * A request, not a level: the harness resolves it to the model's lowest
 * effort on the next send and the console then shows what it chose.
 */
export const THINKING_LOWEST: ThinkingLevel = 'lowest'

/**
 * A chat message's role. Roles live only in memory: transcripts are
 * session-manager entries, and lib/sessions/entry-mapper.ts derives each
 * message's role from its entry as it reads them (a function call reads as
 * `function-call`), so no stored conversation carries a chat role.
 */
export type Role = 'user' | 'assistant' | 'thought' | 'function-call'

/**
 * Who a session is for (`SessionMeta.kind`): a chat a person started, a run
 * an automation started, or a session an end-to-end suite created. The
 * sidebar filters on it; nothing else changes with it.
 */
export type ConversationKind = 'user' | 'automation' | 'e2e'

export const CONVERSATION_KINDS: readonly ConversationKind[] = [
  'user',
  'automation',
  'e2e',
]

export function isConversationKind(value: unknown): value is ConversationKind {
  return (CONVERSATION_KINDS as readonly unknown[]).includes(value)
}

export interface Attachment {
  id: string
  name: string
  size: number
  type: string
  /**
   * Present only for previewable text/image attachments under ~1MB. An image
   * chip with an `attachmentId` but neither this nor `file` is one whose
   * bytes stayed in the store: the transcript read left them out, and the
   * chip fetches its thumbnail when it scrolls into view.
   */
  dataUrl?: string
  /**
   * The picked file, for attachment kinds a worker reads at send time (PDFs go
   * through `pdf::to-markdown` — see `lib/pdf-attachments.ts`). Browser-only and
   * deliberately not persisted: a conversation reloaded from history keeps the
   * chip, not the bytes.
   */
  file?: File
  /**
   * The id session-manager keeps the original bytes under. Present once the
   * send has stored the file, or when the chip was hydrated from a `file`
   * content block; a chip that has one can hand the original back out, which
   * `file` above never could after a reload.
   */
  attachmentId?: string
  /**
   * Where the chip sits in its message's text, as a UTF-16 index: the
   * composer records it on send, and a transcript read takes it back from
   * where the `file` block sits among the text blocks. Copy puts it on the
   * clipboard so a paste lays the chip back in the same place. Absent when
   * the place is not known.
   */
  offset?: number
  /**
   * Read after all the words of an older message, where a chip without a
   * place was put too: its `offset` is the end, but nobody may have put it
   * there, so the message shows it above the words.
   */
  trailing?: true
}

interface BaseMessage {
  id: string
  createdAt: number
}

export interface UserMessage extends BaseMessage {
  role: 'user'
  content: string
  attachments?: Attachment[]
  notification?: boolean
  /**
   * Harness observer that produced a machine-authored notification. Live
   * entries carry it in `origin.binding`; persisted histories recover it
   * from the deterministic `e_fire_*` / `e_expire_*` entry id.
   */
  observerId?: string
  /** An observer's task delivered into this session — machine-sent, not typed. */
  reaction?: boolean
  /** A direct `harness::spawn` task seeding this session — machine-sent, not typed. */
  spawn?: boolean
  /**
   * A validation nudge: the harness re-prompting the turn after the output
   * contract or a `post-turn` validator rejected its result — machine-sent,
   * never typed by anyone.
   */
  validation?: boolean
  /**
   * The firing event (or join inputs) `harness::spawn` appended to the task,
   * split off by the entry mapper: rendered as collapsible JSON, not prose.
   */
  reactionEvent?: { label: 'event' | 'inputs'; json: string }
  /**
   * A console slash command the client handled itself (`/compact`): shown as
   * what the user typed, but no harness turn follows, so it must never mark
   * the session working or seed its title.
   */
  command?: boolean
  /**
   * Client-only, never persisted: the send is still storing the message's
   * files (`uploading`, `done` of `total`) or reading them for the model
   * (`reading`). The bubble shows it so a slow upload never looks like a
   * dropped message; cleared the moment the turn starts or the send fails.
   */
  upload?: UploadProgress
}

export interface UploadProgress {
  phase: 'uploading' | 'reading'
  done: number
  total: number
  /** The attachment ids not stored yet: their chips shimmer. */
  pendingIds?: string[]
}

export interface AssistantMessage extends BaseMessage {
  role: 'assistant'
  content: string
  /**
   * The pictures that follow this segment's prose in the reply (an `image`
   * block of the assistant message: an ACP agent's picture). Each is drawn
   * under the prose, in order; one with an `attachmentId` and no `dataUrl`
   * was read without its bytes and is fetched when it scrolls into view.
   * A reply that opens with a picture has a segment with empty `content`.
   */
  pictures?: Attachment[]
  /**
   * The agent worker that produced the turn (`claude-code`, `pi`), when it
   * says so. A model id alone does not identify an agent: two agents can run
   * the same model, and one agent's model can be anything its provider serves.
   */
  agent?: string
  model?: ModelId
  /**
   * The provider that served it, as the transcript names it (`claude-code`);
   * with a plain `model` id it says which catalog entry the reply was.
   */
  provider?: string
  streaming?: boolean
  /**
   * Why the provider ended this assistant entry. `function_call` marks an
   * intermediate update that continues into function calls; `end` marks the turn's
   * final prose. Older/local fixtures may omit it.
   */
  stopReason?: 'end' | 'length' | 'function_call' | 'aborted' | 'error'
  /**
   * What the memory worker fed this turn (from the entry origin's hook
   * annotations): the bank, how many memories were injected, and their
   * ids so the chip can fetch details on demand.
   */
  memory?: {
    bank: string
    memories: number
    memoryIds: string[]
    /** The bank holding each id (a layer's differ from `bank`); empty on
     * entries from before the annotation. */
    memoryBanks: string[]
    rules?: number
    truncated?: boolean
    /** Recall ran with the semantic (embedding) signal fused in. */
    semantic?: boolean
  }
}

export interface ThoughtMessage extends BaseMessage {
  role: 'thought'
  content: string
  /** 0 when unknown: the record keeps no timing, see `timeThought`. */
  durationMs: number
  streaming?: boolean
  /**
   * Client clock when this window first saw the thought stream. Held only
   * while it streams; settling turns it into `durationMs`.
   */
  startedAt?: number
}

export interface FunctionCallMessage extends BaseMessage {
  role: 'function-call'
  functionId: string
  /**
   * Short user-facing action supplied by the agent_call wrapper. Calls
   * recorded before this field existed omit it and keep the function-id
   * fallback.
   */
  description?: string
  input: unknown
  /**
   * `input` is what the approval gate holds: the transcript has other
   * arguments, or this window has no transcript of the call. The gate cuts
   * long values and masks secrets; one that stands in the same place in the
   * transcript is put back.
   */
  inputExcerpt?: boolean
  /**
   * What the agent wrote, where `input` may not be it: the approval gate holds
   * another request, or the transcript doesn't say which part of the arguments
   * was sent (a call under its target's own name that can be read as the
   * wrapper's). A card must not show it as the request that runs.
   */
  writtenInput?: unknown
  output?: unknown
  durationMs?: number
  running?: boolean
  /**
   * An `agent_call` wrapper whose target function is not known yet (its
   * arguments are still streaming). The UI renders a placeholder instead of
   * the literal `agent_call` while running.
   */
  unresolvedTarget?: boolean
  /**
   * The function id was resolved from an enclosing invocation rather than
   * this record itself — e.g. TracesV2 rendering an inner span of
   * `execute <fn>`. The card header stays verb-less: "calling/called
   * ƒ <fn>" would claim an invocation this card's timing doesn't measure.
   */
  identityInherited?: boolean
  /** awaiting user approval before execution; lifecycle: pending → running → done */
  pendingApproval?: boolean
  /** iii function_call_id — set on pending entries so the approve/deny UI can resolve. */
  functionCallId?: string
  /** iii session_id owning this call — paired with functionCallId for approval::resolve. */
  sessionId?: string
  /** Engine namespace of a held call — shown in the prompt and echoed on approval::resolve. */
  namespace?: string
  /**
   * Present when this pending call is a filesystem-access grant request rather
   * than a plain function-call approval — renders `FilesystemAccessPrompt`
   * instead of the standard approve/deny/always row.
   */
  filesystemAccess?: {
    requestedRoot: string
    attemptedPath?: string
    errorCode?: string
    onceOnly?: boolean
  }
  /**
   * When the approval gate held this call. The gate can hold one call again,
   * so an answer names the hold the person was shown with it.
   */
  pendingAt?: number
  /**
   * A placeholder from a paged transcript read: the call's arguments and
   * result were left out of the page (`TranscriptItem.elided`) because it
   * sits inside a collapsed activity run. The card draws a skeleton in
   * place of the panes; opening the card or expanding the group fetches the
   * whole entries and this flag goes away. `input` is `undefined` while it
   * is set.
   */
  unloaded?: boolean
  /**
   * The call's result was an error: the one fact an elided result keeps
   * (`is_error`), so an unloaded row still knows it.
   */
  failed?: boolean
  /**
   * The transcript entry id of this call's `function_result`, when a read has
   * shown it. It is what lets an open or expand name the exact entries to
   * fetch instead of guessing at ids.
   */
  resultEntryId?: string
}

/**
 * An observer's activity, mirrored from the harness `observer_fired` custom
 * entry (`subscriptions/fired.rs`). Drives the turn-less "observer fired"
 * chat notice and lets the panel keep a fired `once` observer visible after
 * it is disposed. Records written before 0.26 (`trigger_fired`) are read
 * into this shape by the transcript mapper.
 */
/** The live observers that will notify a session, as the chat list shows them. */
export interface ObserverWaiting {
  /** How many live observers will notify it. */
  observers: number
  /** Their event text or label, oldest first; unnamed ones are only counted. */
  labels: string[]
}

/**
 * What a chat waits on the person for: a yes or no (`approval`), an answer its
 * turn holds for (`input`), one its agent asked for while it goes on working
 * (`question`, iii's own), or something only the person can do, somewhere else
 * (`action`: "Wake the Mac").
 */
export type ChatNeed = 'approval' | 'input' | 'question' | 'action'

/** Why a chat's last turn failed (`SessionMeta.status_failure`). */
export interface StatusFailure {
  code: string
  /** When a used-up limit resets (epoch ms), when the provider said it. */
  resetsAtMs?: number
}

/** Since when a session has had its status and its phase, as this tab heard. */
export interface StatusSince {
  /** The status `since` belongs to. */
  status: ConversationStatus
  /** When the session took that status (epoch ms); absent when not heard. */
  since?: number
  /** The same by the engine's clock. */
  at?: number
  /** The `status_reason` that `reasonSince` belongs to. */
  reason?: string
  reasonSince: number
}

export interface ObserverFiredData {
  /** The harness observer id (also the engine observer's). */
  observer_id: string
  /**
   * The observer's target function id (`harness::send` for an observer that
   * notifies the session, else the called function). Records written before the delivery hop carry the
   * legacy words `'notify'` / `'spawn'`; historical spawn records may also
   * carry `model` / `child_session_id`.
   */
  target: string
  /** The observed function and the observer's args and filters. */
  function_id?: string
  args?: Record<string, unknown>
  filters?: Record<string, unknown>
  label?: string
  /** Human-readable event text declared as the observe call's `action`. */
  action?: string
  model?: string
  once: boolean
  /** Durable fire counter after this activity; absent on older records. */
  fires?: number
  /** This activity retired the observer; inspect `retirement_reason` for why. */
  retired: boolean
  scope?: string
  key?: string
  note?: string
  /** Structured outcome on newer records; absent on historical transcripts. */
  outcome?:
    | 'delivered'
    | 'delivery_failed'
    | 'skipped'
    | 'expired'
    | 'unregistered'
    | 'invalidated'
  /** Why an observer was retired, when the outcome ended its lifecycle. */
  retirement_reason?:
    | 'once_consumed'
    | 'max_fires'
    | 'expired'
    | 'unregistered'
    | 'invalidated'
    | 'exhausted'
  /**
   * What the fire delivered: the payload sent to a ƒ-call target (post
   * conditions/projection/stamping; the attempted payload when dispatch
   * failed), or the post-conditions event of an observer that notifies the
   * session. Absent on skip/expiry/gc records and on records from before this
   * field existed.
   */
  payload?: unknown
  fired_at: number
}

/**
 * `kind: 'compaction'` renders the collapsed-history marker in the
 * transcript. The session-manager transcript is the single source of truth
 * for what the provider sees, so this marker is purely presentational.
 * `kind: 'observer-fired'` renders a turn-less observer-fire notice.
 */
export interface SystemMessage extends BaseMessage {
  role: 'system'
  content: string
  tone?: 'info' | 'warn' | 'error'
  /**
   * `notice` is the one-line operational status (compaction progress, an
   * attachment that could not be read, a worktree that landed). `turn-failure`
   * is a turn the provider or iii could not finish and renders as the
   * diagnosis card. `working-dir` marks a session scope change in the same
   * activity-row grammar as function calls and observer fires; `skills` marks
   * the harness re-sending the model its skill index in that same grammar.
   */
  kind?:
    | 'notice'
    | 'compaction'
    | 'observer-fired'
    | 'turn-failure'
    | 'working-dir'
    | 'skills'
    | 'model-note'
    | 'harness-switch'
  /** User-facing remediation supplied by a structured lifecycle record. */
  nextActions?: string[]
  /** Diagnostic context kept behind a collapsed disclosure. */
  technicalDetails?: SystemNoticeTechnicalDetails
  /** Structured facts about a failed turn (`kind: 'turn-failure'`). */
  failure?: SystemNoticeFailure
  /** The scope change behind a `kind: 'working-dir'` marker. */
  scope?: WorkingDirScope
  /** The skill index behind a `kind: 'skills'` marker. */
  skills?: SkillCatalogUpdate
  /** What the model was shown, behind a `kind: 'model-note'` row. */
  note?: ModelNote
  /**
   * Live-only fallback for a durable transcript entry with the same id.
   * It may fill a delivery gap, but must never replace the transcript-backed
   * message when lifecycle and transcript events arrive out of order.
   */
  provisional?: boolean
  summaryText?: string
  tokensBefore?: number
  /**
   * A `compaction` record's phase-3 fields (trigger, threshold, rule, the
   * context before and after, chat-projects contract C). Absent from older
   * records, which read as before.
   */
  compaction?: CompactionFacts
  /** Present on `kind: 'observer-fired'`. */
  observer?: ObserverFiredData
  /** Present on kind: 'harness-switch'. */
  harnessSwitch?: { from: string; to: string }
}

export interface SystemNoticeTechnicalDetails {
  code?: string
  class?: string
  detail?: string
  provider?: string
  model?: string
}

/**
 * What the harness recorded about a failed turn, separated from the prose
 * so the failure card can lay each fact out on its own line. `content` stays
 * the full sentence for exports, announcements, and plain-text fallbacks.
 */
export interface SystemNoticeFailure {
  /** The one-sentence public summary (the harness's `summary`). */
  summary?: string
  retryable?: boolean
  /** The assistant output above the notice is preserved but incomplete. */
  partialResultAvailable?: boolean
  recoveryAttempted?: number
  recoveryMaxAttempts?: number
  phase?: string
  /**
   * A Claude Code account's usage limit (`llm.usage_limit`, D147): the
   * window that is full, when it resets and the turn's account.
   */
  usageLimit?: {
    window: 'five_hour' | 'week' | null
    resetsAtMs: number | null
    account: string | null
  }
  /** A pin to a removed account (`harness.unknown_account`): the id it names. */
  unknownAccount?: string
}

/**
 * A session working-directory change. `path: null` means the session is now
 * unscoped. `cause` says why the scope moved: the user picked a folder, the
 * console recovered to the harness default because the saved folder vanished,
 * the saved folder vanished with nothing to fall back to, or the agent moved
 * the session's work to another folder during its turn.
 */
export interface WorkingDirScope {
  path: string | null
  previousPath?: string | null
  cause: 'selected' | 'recovered' | 'unavailable' | 'moved'
}

/**
 * Text the harness or a hook showed the model mid-turn (a `model_notice`
 * entry). `label` names it for a reader ("memory", "preloaded stale");
 * `mentions` is set for the judge's `<mentions>` block, parsed.
 */
export interface ModelNote {
  label: string
  text: string
  mentions?: ModelNoteMention[]
  /** A memory worker note read back (`@/lib/memory-note`). */
  memory?: MemoryNote
}

export interface ModelNoteMention {
  name: string
  id: string
  status: 'resolved' | 'not-found' | 'unknown-provider' | 'error'
  summary: string
  details?: string
}

/** One row of the skill index the harness handed the model. */
export interface SkillCatalogEntry {
  id: string
  description: string
}

/**
 * The skill index a `kind: 'skills'` marker announces. `available: false` is
 * the harness withdrawing skill guidance altogether (the directory or the
 * `directory::skills::get` function went away); `entries` is then empty.
 */
export interface SkillCatalogUpdate {
  available: boolean
  entries: SkillCatalogEntry[]
  /** Set when the harness sent only what changed ("Available skills
   *  changed: added …; removed …") instead of the whole index. */
  change?: { added: string[]; removed: string[] }
}

export type Message =
  | UserMessage
  | AssistantMessage
  | ThoughtMessage
  | FunctionCallMessage
  | SystemMessage

/**
 * Loose patch shape passed to updateMessage(). Lists every patchable field
 * across every Message variant; consumers pass only what they need. `id`,
 * `role`, and `createdAt` are never patchable. A patch that reads the message
 * is passed as a function of it (`applyMessagePatch`).
 */
export interface MessagePatch {
  content?: string
  attachments?: Attachment[]
  /** UserMessage variant; `undefined` clears it. */
  upload?: UploadProgress
  model?: ModelId
  streaming?: boolean
  durationMs?: number
  running?: boolean
  output?: unknown
  pendingApproval?: boolean
  /** The gate's record of a waiting call, over what the transcript says. */
  functionId?: string
  unresolvedTarget?: boolean
  input?: unknown
  inputExcerpt?: boolean
  writtenInput?: unknown
  /** Set during fcall-start dedupe so resolve handlers know which iii call to resolve. */
  functionCallId?: string
  sessionId?: string
  namespace?: string
  filesystemAccess?: {
    requestedRoot: string
    attemptedPath?: string
    errorCode?: string
    onceOnly?: boolean
  }
  pendingAt?: number
  /** SystemMessage variant. */
  tone?: 'info' | 'warn' | 'error'
  kind?: 'notice' | 'compaction' | 'turn-failure' | 'working-dir' | 'skills'
  nextActions?: string[]
  technicalDetails?: SystemNoticeTechnicalDetails
  failure?: SystemNoticeFailure
  scope?: WorkingDirScope
  skills?: SkillCatalogUpdate
  summaryText?: string
  tokensBefore?: number
}

/** Mirrors session-manager's SessionStatus. */
export type ConversationStatus = 'idle' | 'working' | 'done' | 'error'

export interface ConversationMetadataEdits {
  title?: string
  titleManual?: boolean
  model?: ModelId | null
  thinkingLevel?: ThinkingLevel
  speed?: SpeedLevel
  workingDir?: string | null
  memoryBank?: string | null
  systemPrompt?: SystemPromptState
  /** An own `undefined` value clears the selected agent profile. */
  agentProfile?: AgentProfileSnapshot | undefined
  /** An own `undefined` value records an explicit All-skills selection. */
  skills?: string[] | undefined
}

/** Harness-provided presentation hints for a spawned sub-agent session. */
export type SubagentIcon =
  | 'agent'
  | 'code'
  | 'search'
  | 'terminal'
  | 'database'
  | 'test'
  | 'review'
  | 'docs'
  | 'design'

export type SubagentColor =
  | 'neutral'
  | 'blue'
  | 'purple'
  | 'teal'
  | 'green'
  | 'amber'
  | 'rose'

/**
 * Mirrors `SessionMeta.metadata.subagent_display`. The enums deliberately
 * keep arbitrary wire values out of CSS classes and icon lookup tables.
 */
export interface SubagentAppearance {
  name: string
  icon?: SubagentIcon
  color?: SubagentColor
}

/** Directory agent profile frozen onto session metadata at selection/send. */
export interface AgentProfileSnapshot {
  id: string
  name: string
  model?: ModelId
  reasoningEffort?: ThinkingLevel
  icon?: SubagentIcon
  color?: SubagentColor
  /** The profile's example for the empty composer — a hint, never sent. */
  composerPlaceholder?: string
}

/** How a profile selection reached the session. */
export interface AgentProfileChangeOptions {
  /**
   * An automatic selection (the new-session default) must not rewrite the
   * user's reasoning-effort preference when the profile has none of its own.
   */
  keepThinkingLevel?: boolean
}

export interface Conversation {
  /**
   * The chat reads `working` only because this message was just sent; what
   * it read before. Gone once the server reports a status.
   */
  awaitedTurn?: { messageId: string } & Pick<
    Conversation,
    'status' | 'statusReason' | 'statusFailure'
  >
  /**
   * The engine session_id (`console-<uuid>` for console-created chats).
   * Conversations are backed by the session-manager worker; this id is used
   * verbatim in `session::*` calls and event filters and `harness::send`.
   */
  id: string
  title: string
  /** flips to true after the user explicitly renames; otherwise auto-derived */
  titleManual?: boolean
  /**
   * The conversation's one-line description (the session's `description`),
   * written by the agent (`harness::set-description`) or by the user in
   * Conversation details. Absent when empty.
   */
  description?: string
  /** Who wrote the description (`metadata.description_by`). */
  descriptionBy?: 'agent' | 'user'
  /** When the description last changed (`metadata.description_at_ms`). */
  descriptionAtMs?: number
  /**
   * The chat project it belongs to (`metadata.project_id`): a project id, or
   * `none` when it was kept out of every project on purpose. Absent: none
   * stamped yet.
   */
  projectId?: string
  /** `agent` once the agent named the conversation (`metadata.title_by`, D13). */
  titleBy?: 'agent'
  /**
   * Who the session is for. Absent means `user`: a local draft, or a
   * session-manager that predates kinds. A spawned sub-agent carries its
   * own value but is listed under its root's (see `conversation-view`).
   */
  kind?: ConversationKind
  model: ModelId | null
  /**
   * Per-session reasoning effort, persisted as session metadata. Drafts seed
   * it from the most recently chosen effort, just like `model`.
   */
  thinkingLevel?: ThinkingLevel
  /**
   * Per-session inference speed, persisted as session metadata `speed`
   * (absent = standard). Drafts seed it from the most recently chosen speed,
   * like `thinkingLevel`. Sent only to models that advertise the tier.
   */
  speed?: SpeedLevel
  /**
   * Per-session filesystem scope root. Confines this chat's shell/coder
   * operations to one project directory. Chosen explicitly (no silent default),
   * shown as a full-path banner, and re-scopable mid-conversation.
   */
  workingDir?: string | null
  /**
   * A new chat the person set to "No project": it starts unscoped, and the
   * last-used folder is never pre-filled into it. Local to the draft;
   * picking a folder clears it.
   */
  noProject?: boolean
  /**
   * Named memory bank for this chat (session metadata `memory_bank`). The
   * memory worker injects that bank's rules + recalled memories into every
   * turn and extracts new memories back into it. Null = the worker's
   * configured default bank.
   */
  memoryBank?: string | null
  /**
   * System-prompt choice for this chat (session metadata `system_prompt`).
   * Picked on the new-session screen before the first send, read-only after
   * it — which is why it lives on the record rather than in ChatView state:
   * ChatPanel keys ChatView by conversation id, so a local reset on a tab
   * switch would be invisible with no interactive control left to show it.
   * Omitted = `DEFAULT_SYSTEM_PROMPT_STATE`.
   */
  systemPrompt?: SystemPromptState
  /** Selected Directory agent profile, frozen for session identity/rendering. */
  agentProfile?: AgentProfileSnapshot
  /**
   * The harness that runs this conversation (chat harnesses D5, D6): picked
   * on a draft, changed after that only by `harness::switch`; the session's
   * `harness`, else its `metadata.agent`. Absent = the engine's default
   * harness (`iii`); read it through `conversationHarnessId`.
   */
  harness?: string
  /**
   * The session names no harness of its own; `harness` came from
   * `metadata.agent`. Such a chat cannot be switched.
   */
  legacyHarness?: true
  /**
   * The harnesses that ran this conversation before a `harness::switch`, by
   * id, the one that ran last at the end (`SessionMeta.earlier_harnesses`).
   * May name the current one: read it through `earlierHarnessIds`.
   */
  earlierHarnesses?: string[]
  /** Undefined/empty means all model-invocable skills; otherwise exact IDs. */
  skills?: string[]
  /**
   * One-time conversion of legacy skill addons after an authoritative empty
   * transcript read. `candidate` retains the legacy body while hydration is
   * pending; `ready` carries the complete body-free metadata replacement.
   * `empty` remembers a successful empty transcript read so metadata that
   * arrives later can be finalized immediately.
   */
  legacySkillMigration?:
    | {
        state: 'empty'
        metadata?: Record<string, unknown>
        edits?: ConversationMetadataEdits
      }
    | {
        state: 'candidate' | 'ready'
        metadata: Record<string, unknown>
        edits?: ConversationMetadataEdits
      }
  /** Whether durable transcript entries already exist for this session. */
  started?: boolean
  /** Raw SessionMeta.metadata, retained because session::set-meta replaces it. */
  sessionMetadata?: Record<string, unknown>
  /** The server holds a title for it. Only then does an empty one in an event
   *  mean that it was cleared; else the chat keeps the one it has here until
   *  one is stored. */
  serverTitled?: boolean
  /** Last authoritative SessionMeta/event timestamp; excludes local UI edits. */
  serverMetaUpdatedAt?: number
  /** Last authoritative title/metadata timestamp for unordered events. */
  serverMetadataUpdatedAt?: number
  /** Last authoritative lifecycle timestamp for unordered status events. */
  serverStatusUpdatedAt?: number
  messages: Message[]
  /** Whether authoritative session metadata established root vs child. */
  hierarchyResolved?: boolean
  /**
   * Spawn-parent session id, from the child session's
   * `SessionMeta.metadata.parent_session_id` (set by the harness on spawn).
   * Absent for root/orchestrator chats. Drives the sidebar tree grouping.
   */
  parentId?: string
  /** Parent function call that created this sub-agent session. */
  parentFunctionCallId?: string
  /** Spawn depth: 0 = root orchestrator (from `metadata.depth`). */
  depth?: number
  /**
   * Who created this child session (from `metadata.spawned_by`, stamped by the
   * harness): an observer's reaction or an agent's direct `harness::spawn`.
   * Absent on root chats and pre-existing sessions. Drives the sidebar icon.
   * Sessions written before 0.26 stamp a reaction `trigger`; readers map it
   * to `observer`.
   */
  spawnedBy?: 'observer' | 'agent'
  /** Optional chip identity from `metadata.subagent_display`. */
  subagentAppearance?: SubagentAppearance
  /** Driver-owned session status (spinner + sidebar indicator). */
  status?: ConversationStatus
  statusReason?: string
  /** Why the last turn failed, as a code; read it while `status` is `error`. */
  statusFailure?: StatusFailure
  /**
   * When its status changed (epoch ms), as the session says; from a
   * session-manager without `status_since`, as far as this tab heard it.
   */
  statusChangedAt?: number
  /**
   * Live observers that will notify this session (`harness::observers::waiting`):
   * a finished chat that has them is waiting on an observation, not idle.
   * Joined onto the list by the chat panel; absent when none.
   */
  waitingOn?: ObserverWaiting
  /** An unsent chat a page opened in a column with its own words: not the
      person's draft until they write in it. */
  placedDraft?: true
  /**
   * What the session waits on the person for (`harness::needs-you::list`).
   * Joined onto the list by the chat panel; absent when nothing does.
   */
  needsYou?: ChatNeed
  /**
   * How what the chat is linked to stands (`harness::links::standing`): its
   * metadata only names it. Joined onto the list by the chat panel.
   */
  linkReadings?: readonly LinkReading[]
  /** Since when it waits on the person (epoch ms), when the harness said it:
   *  the newest of what it waits for. */
  needsYouSince?: number
  /** When the newest came of what holds one of its sub-agents, in the list or
   *  not (epoch ms); `Infinity` for an approval. */
  asksBelow?: number
  /**
   * The person put it to sleep (`session::snooze`), also once its time has
   * come. Joined onto the list; absent on an engine without snooze.
   */
  snoozed?: ChatSnooze
  /** It was settled (`session::settle`), joined on the same way. */
  settled?: ChatSettled
  /** The group the person put it in (`session::groups`), joined on the same way. */
  chatGroup?: ChatGroup
  /** When the current status began, for a change this tab heard. */
  statusSince?: StatusSince
  /** Local-only until the first send creates the session server-side. */
  draft?: boolean
  /**
   * Unsent composer input restored from `SessionMeta.draft` (persisted via
   * `session::set-draft`, so a page refresh doesn't lose what was typed).
   * Distinct from `draft` above, which marks a not-yet-created session.
   */
  draftText?: string
  /**
   * Composer chips restored from `SessionMeta.draft_attachments` (or the
   * live list this tab recorded). Restored chips carry `attachmentId` but no
   * `file`; ChatView hydrates the bytes in the background so a send can
   * expand them like a fresh attach.
   */
  draftAttachments?: Attachment[]
  /** Transcript fetched from session-manager at least once. */
  hydrated?: boolean
  /**
   * Where the loaded window of the transcript ends at the top. Hydration
   * fetches only the newest page; scrolling up asks for the page before
   * `oldestEntryId` while `hasMore` holds. Absent until the first page lands
   * (and on backends that never page).
   */
  history?: {
    hasMore: boolean
    /** The first entry held — the exclusive anchor for the next page up. */
    oldestEntryId?: string
    loadingOlder?: boolean
    /** The last page-up failed; the list offers a retry. */
    error?: string
  }
  createdAt: number
  updatedAt: number
}

const KNOWN_ROLES: ReadonlySet<Role> = new Set<Role>([
  'user',
  'assistant',
  'thought',
  'function-call',
])

export function isKnownRole(role: unknown): role is Role {
  return typeof role === 'string' && KNOWN_ROLES.has(role as Role)
}
