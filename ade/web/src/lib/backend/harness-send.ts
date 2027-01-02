/**
 * Typed wrappers over the Rust harness's consumer surface — `harness::send`,
 * `harness::stop`, `harness::status`. Shapes mirror the golden schemas in
 * `harness/tests/golden/schemas/harness.{send,stop,status}.json`.
 *
 * These helpers go through `IiiClient.call`. `harness::send` returns
 * immediately after persisting the user message and seeding (or merging
 * into) the turn — the transcript then streams via session-manager events,
 * not from this response.
 */

import type { FileBlock } from '@/lib/attachments/store'
import type { IiiClient } from '@/lib/iii-client'

/** Reasoning effort the harness forwards to the router. */
export type HarnessThinkingLevel =
  | 'off'
  | 'minimal'
  | 'low'
  | 'medium'
  | 'high'
  | 'xhigh'

/** How allowed functions reach the model (harness.md § Exposure modes). */
export type ExposeMode = 'agent_call' | 'native'

/**
 * Fail-closed dispatch policy. Absent (or with an empty `allow`) the harness
 * denies every model-requested call — a plain chat loop.
 */
export interface HarnessFunctionPolicy {
  allow?: string[]
  deny?: string[]
  expose?: ExposeMode
}

/** The turn's deliverable; defaults to free text. */
export type HarnessOutputContract =
  | { type: 'text' }
  | { type: 'json'; schema?: unknown }

/** Per-send options frozen onto the turn record. */
export interface HarnessSendOptions {
  /** Directory agent profile id the session runs as, resolved server-side
   * (MOT-4485). Session-creating sends only — the harness REFUSES it on a
   * session with a prior turn, and combined with either prompt field. */
  agent?: string
  /** Sticky per session: a send that omits BOTH prompt fields inherits the
   * prior turn's resolved prompt; naming either field resolves fresh (a bare
   * strategy is the harness's reset-to-default escape hatch). */
  system_prompt?: string
  /** How `system_prompt` combines with the built-in identity prompt:
   * `enrich` (harness default) appends it; `override` replaces it
   * verbatim. Snake_case values travel on the wire as-is. */
  system_prompt_strategy?: 'enrich' | 'override'
  max_turns?: number
  thinking_level?: HarnessThinkingLevel
  /** Provider-native options, namespaced by provider id. */
  provider_options?: Record<string, unknown>
  /** The harness picks the model's lowest effort; exclusive with the two above. */
  reasoning?: 'lowest'
  output?: HarnessOutputContract
  functions?: HarnessFunctionPolicy
  /** Omitted/empty means all model-invocable skills; otherwise exact IDs. */
  skills?: string[]
  /** Still queued when the harness starts again, the message is held (`held`)
   * instead of sent. Older harnesses ignore it. */
  hold_on_restart?: boolean
  /** While a turn runs, wait for its end instead of joining it. Older harnesses
   * ignore it. */
  after_turn?: boolean
  /** Model, effort and speed are the conversation's: while the message waits,
   * `harness::repick_queued` changes them. Older harnesses ignore it. */
  model_follows?: boolean
  /** Tracing passthrough (session_id / message_id propagate as baggage). */
  metadata?: Record<string, unknown>
}

/** Session create/ensure options applied when the send materialises it. */
export interface HarnessSessionInit {
  title?: string
  /** Lands on `SessionMeta.metadata` — the tenancy hook. */
  metadata?: Record<string, unknown>
}

/** A text content block on a structured user message. */
export interface HarnessTextBlock {
  type: 'text'
  text: string
}

/**
 * An image content block on a structured user message — wire-identical to the
 * harness's `ContentBlock::Image` (`harness/src/types/content.rs`), which the
 * Anthropic and OpenAI providers map onto their own image shapes. `data` is
 * base64 without a data-URL prefix. `attachment_id` names the stored original
 * (the `file` block on the same message) so session-manager can hand the
 * picture back without its bytes when a reader asks for a light transcript.
 */
export interface HarnessImageBlock {
  type: 'image'
  mime: string
  data: string
  attachment_id?: string
}

/**
 * A reference to bytes session-manager stores — wire-identical to the
 * harness's `ContentBlock::File`, which it strips before the model sees the
 * message. The text and image expansions still carry what the model reads;
 * this block is what lets the console hand the original back out later.
 */
export type HarnessFileBlock = FileBlock

export type HarnessContentBlock =
  | HarnessTextBlock
  | HarnessImageBlock
  | HarnessFileBlock

/**
 * The structured form of `harness::send`'s `message` (MessageInput::Message
 * with `role: user`). The console uses it when a send carries `#file(...)`
 * attachment blocks or an attached image; plain sends keep the string-sugar
 * form.
 */
export interface HarnessUserMessage {
  role: 'user'
  content: HarnessContentBlock[]
  timestamp: number
}

export interface HarnessSendRequest {
  /** Omit to create a new session. */
  session_id?: string
  /** A string is sugar for a user text message. */
  message: string | HarnessUserMessage
  /** Omitted on a side chat: the engine runs it on its lock (chat-projects §2.2). */
  model?: string
  provider?: string
  /** Webhook dedupe: a repeated key returns the original `{session_id, turn_id}`. */
  idempotency_key?: string
  /**
   * The harness that runs the conversation (harness 1.14.0): `iii` runs as
   * before; another id is `unsupported_harness`, and `iii` for a session
   * another harness runs is `harness_mismatch`. Sent only to an engine with
   * the harness catalogue.
   */
  harness?: string
  session?: HarnessSessionInit
  options?: HarnessSendOptions
}

export interface HarnessSendResponse {
  session_id: string
  turn_id: string
  accepted: boolean
  /** True when folded into an in-flight turn (steering). */
  merged?: boolean
  /**
   * True when the message was queued while a step was streaming; it lands in
   * the transcript when the stream ends.
   */
  queued?: boolean
  /** True when `idempotency_key` matched an earlier send. */
  deduplicated?: boolean
  /** What `options.reasoning` resolved to; both fields absent = provider decides. */
  reasoning?: { thinking_level?: string; reasoning_effort?: string }
}

/** The coarse, harness-internal turn lifecycle (harness.md § API Reference). */
export type HarnessTurnStatus =
  | 'running'
  | 'awaiting_functions'
  | 'completed'
  | 'cancelled'
  | 'failed'

export interface HarnessChildRef {
  function_call_id: string
  session_id: string
  turn_id: string
}

/** One active observer: an observer the session created that will notify it. */
export interface HarnessActiveObserver {
  observer_id: string
  /** The observed function and the observer's args and filters. */
  function_id?: string
  args?: unknown
  filters?: unknown
  created_at: number
  expires_at?: number
}

/**
 * One message parked in the harness's per-session queue while a step streams
 * (mirrors `harness_queue` rows surfaced by `harness::status`). `message` is
 * the wire AgentMessage; only text blocks matter for preview purposes.
 */
/** `harness::status` → `queued[].channel` (harness/src/functions/send.rs `DeliveryChannel`). */
export type HarnessDeliveryChannel = 'direct' | 'invoked-agent' | 'notification'

export interface HarnessQueuedMessage {
  id: string
  session_id: string
  /** Deterministic transcript entry id the drain will append under. */
  entry_id: string
  message: {
    role: string
    content?: Array<{ type: string; text?: string; attachment_id?: string }>
  }
  origin?: unknown
  /** How the row reached the session: `direct` is a person (or a client acting
   *  as one); `notification` an observer or system notice; `invoked-agent` a
   *  sub-agent's opening task. Absent on rows parked by an older harness. */
  channel?: HarnessDeliveryChannel
  /** Held since a restart or a Stop: goes on with `harness::resume_queued` or the
   *  person's next message. Absent from older harnesses. */
  held?: boolean
  /** Why. What waits for a `limit` is not released by the person's next message. */
  held_for?: 'restart' | 'stop' | 'limit' | 'unconfirmed' | 'edit'
  /** Its send asked to be held: a Stop leaves it in the queue. */
  hold_on_restart?: boolean
  /** It waits for the end of the turn, and gets one of its own. */
  after_turn?: boolean
  /** Its model and effort are the conversation's (`options.model_follows`). */
  model_follows?: boolean
  /** What its own turn runs on, in iii's loop. */
  picks?: {
    model: string
    provider?: string
    thinking_level?: string
    provider_options?: Record<string, unknown>
  }
  /** The same in another harness. */
  turn_opts?: { model?: string; provider?: string; thinking_level?: string }
  /** It is a command, or starts a fresh session: nothing joins a turn past it. */
  alone?: { compact?: boolean }
  /** Set on words said aloud. */
  voice?: unknown
  queued_at: number
}

export interface HarnessStatusReport {
  session_id: string
  turn_id: string | null
  status: HarnessTurnStatus
  step: number
  turn_count: number
  depth: number
  max_turns: number
  validation_retries: number
  max_validation_retries: number
  transient_resumes: number
  max_transient_resumes: number
  partial_result_available: boolean
  /** function_call_ids parked awaiting a deferred result / approval. */
  pending_function_calls: string[]
  children: HarnessChildRef[]
  /**
   * The session is observing: a completed turn is parked rather than
   * terminal while this is true. Absent from harnesses built before the
   * rename, which send only `expects_wake`.
   */
  observing?: boolean
  /** Deprecated alias of `observing`, kept for harnesses built before the rename. */
  expects_wake?: boolean
  /** The session's active observers; omitted when it is not observing. */
  observers?: HarnessActiveObserver[]
  /** Deprecated alias of `observers`, kept for harnesses built before the rename. */
  armed_wakes?: HarnessActiveObserver[]
  /** Messages queued while a step streams, in arrival order. */
  queued?: HarnessQueuedMessage[]
  /** Messages sent into a running turn of another harness, oldest first. */
  steered?: { entry_id: string; state: string }[]
  result?: unknown
  result_error?: string | null
  /**
   * The Claude Code account the turn runs on and why (verbose only, an
   * engine with chat-projects phase 4).
   */
  account?: { id: string; source?: string } | null
  /** The last generate step's context accounting (verbose only). */
  context?: {
    total: number
    usable: number
    free: number
    categories?: { tools?: number; overhead?: number }
    /** Phase 3 (contract C): read it with `parseSnapshotAutocompact`. */
    autocompact?: unknown
  }
  /** The agent's execution list (`harness::todo`); absent without one. */
  todo?: HarnessTodoList
}

export interface HarnessTodoItem {
  label: string
  status: 'pending' | 'in_progress' | 'completed'
  group?: string
  detail?: string
}

export interface HarnessTodoList {
  /** The current list; empty when only finished lists remain. */
  items: HarnessTodoItem[]
  updated_at_ms: number
  /** Lists the agent finished, oldest first; absent from older harnesses. */
  finished?: { items: HarnessTodoItem[]; finished_at_ms: number }[]
}

export interface HarnessStopResponse {
  stopping: boolean
}

/** Whether a status report represents a turn that is still in flight. */
export function isTurnActive(status: HarnessTurnStatus): boolean {
  return status === 'running' || status === 'awaiting_functions'
}

/**
 * The deterministic session-manager entry id the harness assigns to the user
 * message when `harness::send` carries an `idempotency_key` — `e_idem_<key>`
 * with unsafe characters replaced (mirrors `harness/src/ids.rs`). The console
 * predicts it so an optimistically-appended user row reconciles in place when
 * the `session::on-message-added` snapshot arrives.
 */
export function predictedUserEntryId(idempotencyKey: string): string {
  const safe = idempotencyKey.replace(/[^A-Za-z0-9_-]/g, '_')
  return `e_idem_${safe}`
}

/** Chat-side system-prompt selection: a resolved body + combine strategy. */
export interface SystemPromptSelection {
  body: string
  strategy: 'enrich' | 'override'
}

/**
 * Map a selection to `harness::send` option fields. Default (null) or a
 * blank body yields NO fields — the send looks exactly like today's.
 */
export function toSystemPromptOptions(
  sel: SystemPromptSelection | null | undefined,
): Pick<HarnessSendOptions, 'system_prompt' | 'system_prompt_strategy'> {
  if (!sel || !sel.body.trim()) return {}
  return { system_prompt: sel.body, system_prompt_strategy: sel.strategy }
}

export function toSkillOptions(
  skills: string[] | undefined,
): Pick<HarnessSendOptions, 'skills'> {
  return skills?.length ? { skills } : {}
}

/**
 * Call `harness::send`: persist the user message and seed (or merge into)
 * the turn. Returns before the turn runs.
 */
export function sendTurn(
  client: Pick<IiiClient, 'call'>,
  req: HarnessSendRequest,
): Promise<HarnessSendResponse> {
  return client.call<HarnessSendResponse>(
    'harness::send',
    req as unknown as Record<string, unknown>,
  )
}

/**
 * Call `harness::stop`: set the abort flag and `router::abort` any live
 * stream. Omit `turnId` to stop the session's current turn. A person pressed
 * Stop, so a parked session's observer deadline must not start another turn.
 */
export async function stopTurn(
  client: Pick<IiiClient, 'call'>,
  sessionId: string,
  turnId?: string,
): Promise<boolean> {
  const res = await client.call<HarnessStopResponse>('harness::stop', {
    session_id: sessionId,
    quiet_deadlines: true,
    ...(turnId ? { turn_id: turnId } : {}),
  })
  return Boolean(res?.stopping)
}

/**
 * Call `harness::status`: a point-in-time read of the session's turn
 * record. Returns `null` when no turn has ever run for the session.
 */
export function getTurnStatus(
  client: Pick<IiiClient, 'call'>,
  sessionId: string,
): Promise<HarnessStatusReport | null> {
  return client.call<HarnessStatusReport | null>('harness::status', {
    session_id: sessionId,
    verbose: true,
  })
}
