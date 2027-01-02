import type { ChecklistState } from '@/components/chat/checklist/checklist'
import type { PlacedFileBlock } from '@/lib/attachments/placement'
import type { SnapshotAutocompact } from '@/lib/autocompact'
import type { ChatNeed, ModelId, ObserverWaiting } from '@/types/chat'
import type { HarnessImageBlock } from './harness-send'
import type { SessionObserverInfo } from './observers'

/**
 * The streaming contract every ChatBackend honors. The order is:
 *   (thought-start ... thought-token* ... thought-end)?
 *   (fcall-start ... fcall-end)*
 *   (assistant-token+ ... assistant-end)?
 *
 * Aborts may interrupt at any token boundary; the consumer's `finally` is
 * responsible for closing out streaming flags. Errors that aren't aborts
 * surface either as a thrown exception or as an `fcall-end` payload whose
 * `output` carries the error shape (caller-defined).
 *
 * See PLAYGROUND.md for the full contract.
 */
export type StreamEvent =
  | { kind: 'thought-start' }
  | { kind: 'thought-token'; token: string }
  | { kind: 'thought-end'; durationMs: number }
  | {
      kind: 'fcall-start'
      functionId: string
      /** Engine namespace of a held call; echoed back when resolving it. */
      namespace?: string
      input: unknown
      pendingApproval?: boolean
      /** iii function_call_id — needed to resolve approval. */
      functionCallId?: string
      /** iii session_id owning this call — needed to resolve approval. */
      sessionId?: string
      /**
       * Present when the pending approval is a filesystem-access request
       * (`PendingApprovalRecord.kind === 'filesystem_access'`) rather than a
       * plain function-call approval. Drives `FilesystemAccessPrompt` instead of
       * the standard approve/deny/always row.
       */
      filesystemAccess?: {
        requestedRoot: string
        attemptedPath?: string
        errorCode?: string
        onceOnly?: boolean
      }
      /** The gate's `pending_at` of the hold: an answer names it. */
      pendingAt?: number
    }
  | {
      kind: 'fcall-end'
      output: unknown
      durationMs: number
      /**
       * iii function_call_id of the call that ended. Parallel function calls (and
       * approval-resolved calls, which emit no fcall-start) finish out of
       * order, so the consumer MUST match the end to its card by this id, not
       * by "the most recently started call".
       */
      functionCallId?: string
    }
  | {
      /**
       * A call left the pending-approval set without executing (aborted, or
       * resolved out-of-band): clear its card's approval prompt so it doesn't
       * hang on "approving…". A resolved-and-executed call also emits
       * `fcall-end`; both patching to non-pending is idempotent.
       */
      kind: 'fcall-approval-cleared'
      functionCallId: string
      /**
       * True when the approval was allowed: the released call is now
       * executing, so the card flips to the running state until its result
       * pairs in from the transcript.
       */
      running?: boolean
    }
  | { kind: 'assistant-token'; token: string }
  | { kind: 'assistant-end' }
  | {
      /**
       * A compaction finished. ChatView consumes this to append a compaction
       * marker into the conversation so the CTX bar drops to the
       * post-compaction count without wiping the user's transcript. On the
       * real backend the marker renders from the session's `compaction` custom
       * entry instead; this event is emitted by mock/playground backends.
       */
      kind: 'compaction'
      /** 'async' = post-TurnEnd background; 'sync' = pre-flight in-turn. */
      mode: 'async' | 'sync'
      summaryText: string
      tokensBefore: number
      compactionEntryId: string
      tailStartId: string | null
    }
  | {
      /**
       * Surfaces the assistant turn's terminal `stop_reason` when it's
       * NOT a clean `end`. Without this the UI used to swallow every
       * non-clean termination — `length` (max_tokens hit), `error`
       * (provider failure mid-stream), `aborted` (user/timeout abort)
       * — and the user saw a truncated reply with no indication of why.
       * ChatView renders this as a system notice with appropriate tone.
       */
      kind: 'stop-reason'
      reason: 'length' | 'error' | 'aborted' | 'function_call'
      /** Optional explanatory text, e.g. the provider's error_message. */
      message?: string
      /** Stable transcript id when this notice also has a persisted entry. */
      entryId?: string
      /** The assistant output above is preserved evidence, not a successful result. */
      partialResultAvailable?: boolean
      /** The code `harness::send` was refused with (`harness_mismatch`). */
      code?: string
    }
  | {
      /**
       * Pre-content turn lifecycle, for the thinking shimmer's detail line.
       * `accepted` = harness::send seeded a turn (step-0 sits on the durable
       * queue); `merged` = folded into an in-flight turn; `queued` = parked
       * in the server-side queue (the queued strip owns that surface);
       * `started` = harness::on-turn-started was called, the loop is running.
       */
      kind: 'turn-status'
      phase: 'accepted' | 'merged' | 'queued' | 'started'
      /** The effort the harness chose for a `lowest` request. */
      reasoningEffort?: string
    }

export interface ChatStreamOptions {
  /** The send was refused after `signal` aborted, when the stream is over. */
  onSendFailed?: (error: Error) => void
  signal?: AbortSignal
  /**
   * Reasoning effort for the turn. `default` omits the override; exact native
   * values also travel through namespaced provider options.
   */
  thinkingLevel?: import('@/types/chat').ThinkingLevel
  /**
   * Inference speed for the turn (`standard` | `fast`). Set only for a model
   * that advertises speed tiers — then always, so Standard resets a prior
   * Fast — and sent as `provider_options.<provider>.speed`; the provider maps
   * it onto its own priority route. Absent keeps the request unchanged.
   */
  speed?: import('@/types/chat').SpeedLevel
  /**
   * Per-session filesystem scope root. The real backend forwards it as
   * `harness::send` `options.metadata.fs_scope.root`.
   */
  workingDir?: string | null
  /**
   * Per-session system-prompt selection. The real backend forwards it as
   * `harness::send` `options.system_prompt` +
   * `options.system_prompt_strategy`; omitted/null sends neither field
   * (provider default identity prompt). Mock backends ignore this.
   */
  systemPrompt?: import('./harness-send').SystemPromptSelection | null
  /**
   * Directory agent profile id, forwarded as `harness::send` `options.agent`
   * (resolved server-side, MOT-4485). First send of a session only — the
   * harness refuses it once a turn exists. Mutually exclusive with
   * `systemPrompt`/`skills`: the profile supplies both.
   */
  agent?: string
  /**
   * The conversation's harness, forwarded as `harness::send`'s `harness`
   * (chat harnesses M2). Absent on an engine without the catalogue.
   */
  harness?: string
  /** `options.after_turn`: wait for the end of the running turn. */
  afterTurn?: boolean
  /** First-send skill curation. Undefined/empty means all skills. */
  skills?: string[]
  /**
   * Extra text content blocks appended after the prompt on the outgoing
   * user message — `#file(...)` mention expansions (`<attached-file …>`
   * blocks). When present the real backend sends a structured
   * `harness::send` message instead of the string-sugar form. Mock
   * backends ignore this.
   */
  attachedBlocks?: string[]
  /**
   * Image content blocks appended after the text on the outgoing user message
   * — an attached, dropped or pasted picture, sent as a picture rather than as
   * prose about one. The real backend forwards them as
   * `ContentBlock::Image { mime, data }`, which the Anthropic and OpenAI
   * providers map onto their own image shapes. Mock backends ignore this.
   */
  attachedImages?: HarnessImageBlock[]
  /**
   * References to the attachments' original bytes, stored in session-manager
   * before the send (`session::put-attachment`). They ride BETWEEN the text
   * and the images and ADD to them: the harness strips `file` blocks before
   * the model sees the message, so the expansions above are still what it
   * reads. A reference whose chip sat inside the words carries that place
   * (`offset`) and goes between the text blocks there instead. Mock
   * backends ignore this.
   */
  attachedFiles?: PlacedFileBlock[]
  /** mean delay between assistant tokens, in ms */
  meanDelayMs?: number
  /**
   * Per-send message id (`msg-<uuid>`). The harness derives the user
   * message's session-manager entry id from it (`<message_id>-user-0`), so
   * the console's optimistic user message reconciles in place when the
   * `session::on-message-added` snapshot arrives. The real backend mints one
   * when omitted.
   */
  messageId?: string
  /**
   * Stable session_id for the chat conversation. All `stream()` calls
   * for the same conversation must pass the same value so the engine
   * groups every turn under one session in the traces UI.
   *
   * The real backend uses it as the `session_id` in `harness::send` and as
   * the `input.session_id` filter on its scoped
   * `harness::on-turn-completed` / `approval::on-*` observers; the mock
   * backend ignores it. When omitted, the
   * real backend falls back to a fresh `console-<uuid>` (one session per
   * send) so callers that haven't been updated yet still work.
   */
  sessionId?: string
  /**
   * Whether the optional standalone `approval-gate` worker is connected. When
   * `false`, the real backend skips the `approval::on-pending-*` observers
   * and the `approval::list-pending` catch-up read — those
   * functions don't exist without the gate. Defaults to `true` so callers that
   * haven't been updated keep the approval surface.
   */
  approvalGateAvailable?: boolean
  /**
   * Whether a pending approval belongs on this chat surface. The real backend
   * uses an unscoped approval subscription when provided, then applies this
   * live predicate so approvals held by newly-created subagent sessions can be
   * mirrored into their parent chat while retaining the child session id for
   * resolution.
   */
  approvalSessionMatcher?: (approval: {
    session_id: string
    session_metadata?: Record<string, unknown> | null
  }) => boolean
  /**
   * ChatView keeps approval events subscribed for the lifetime of the selected
   * conversation. Set this on a turn stream to avoid a second subscription
   * delivering the same pending card while that watcher is active.
   */
  approvalEventsExternallyManaged?: boolean
  /**
   * A side chat on an engine with side chats (chat-projects §2.2): the send
   * names no model, provider, effort, functions, skills, prompt, agent or
   * folder. The harness runs it on the side chat's lock, and refuses a
   * different value with `side_chat_locked`.
   */
  sideChatLocked?: boolean
}

/** Events that an approval watcher can deliver outside a running turn. */
export type ApprovalStreamEvent = Extract<
  StreamEvent,
  { kind: 'fcall-start' | 'fcall-approval-cleared' }
>

export interface ApprovalWatchOptions {
  /** Root session displayed by the chat surface. */
  sessionId: string
  /** Skip all approval RPCs when the optional gate worker is absent. */
  approvalGateAvailable?: boolean
  /** Filters global approval events to this conversation and its descendants. */
  approvalSessionMatcher?: ChatStreamOptions['approvalSessionMatcher']
  /** Changes when the visible child-session tree changes, forcing a catch-up. */
  refreshKey?: string
}

export type CompactResult =
  | {
      status: 'ok'
      tokensBefore: number
      autoContinued: boolean
      summaryText: string
      /** Exact session-manager entry id of the persisted compaction marker. */
      compactionEntryId: string
      /**
       * Every transcript row this compaction wrote (the start notice and the
       * marker); defaults to the marker alone.
       */
      ownEntryIds?: string[]
    }
  | { status: 'busy' }
  | { status: 'overflow'; message: string }
  | { status: 'empty' }
  | { status: 'error'; message: string }

export type HarnessSwitchResult =
  | { status: 'switched'; from: string; to: string }
  | { status: 'refused'; code: string | null; message: string }

/** `unconfirmed`: the turn ended first, or the worker could not hand it over. `joined`: the harness's worker does not tell. */
export type SteeredState = 'joined' | 'waiting' | 'read' | 'unconfirmed'
export interface SteeredMessage {
  /** The message's transcript entry. */
  id: string
  state: SteeredState
}

/**
 * Preview of a message parked in the harness's server-side queue while a step
 * streams. `id` is the deterministic transcript entry id the drain will
 * append under — the same id the drained row arrives with, so consumers can
 * dedupe against local drafts and the transcript.
 */
export interface QueuedMessagePreview {
  id: string
  text: string
  queuedAt: number
  /**
   * Who parked the row: `direct` is a person's message (this tab or another);
   * anything else is the harness talking to the agent (an observer or system
   * `notification`, a sub-agent's `invoked-agent` task). Absent when the
   * harness predates the field, which the strip treats as a person's message.
   */
  channel?: QueuedMessageChannel
  /** The row's origin as queued; `{notification: true}` marks a notification. */
  origin?: unknown
  /** Held since the harness started again or a Stop: sent on `resumeQueued`, or with
   *  the person's next message, never by itself. */
  held?: boolean
  /** Held while somebody edits it: it goes on once that is done. */
  forEdit?: boolean
  /** Held for a usage limit: it goes on by itself once that is over. */
  forLimit?: boolean
  /** Its client shows held messages, so a Stop can hold it (`stopAndHold`). */
  canHold?: boolean
  /** `text` is all there is to the message, so a new text can replace it. */
  plain?: boolean
  /** It waits for the end of the running turn instead of joining it. */
  afterTurn?: boolean
  /** iii's running turn reads it, between two steps. */
  joins?: boolean
  /** Words said aloud: they never join another harness's turn as typed ones. */
  aloud?: boolean
  /** Held because the agent did not say whether it took it: only the person sends it
   *  again. */
  unconfirmed?: boolean
  /** What its own turn runs on. Absent when it joins another, and when its harness picks. */
  model?: ModelId
  /** The effort it names; `null` for a command, which has none. */
  effort?: string | null
  /** `model` and `effort` are the conversation's: another pick changes them. */
  follows?: boolean
}

/** What became of a queued message that was sent at once (`harness::send_queued`). */
export type SentNow =
  | 'joined'
  | 'started'
  | 'next'
  | 'unconfirmed'
  | 'held'
  | 'gone'

export type QueuedMessageChannel = 'direct' | 'invoked-agent' | 'notification'

/**
 * The harness's own context accounting for a session's last generate step
 * (`harness::status` → `context`): `total` is what the request cost, `usable`
 * the input budget it was fit into (the model's window minus the output
 * allocation), `free` what was left of that budget.
 */
export interface ContextUsageReport {
  total: number
  usable: number
  free: number
  /**
   * The snapshot's auto-compact (chat-projects phase 3, contract C): the
   * size, the effective threshold and the rule as the last turn resolved
   * them. Absent from an older harness.
   */
  autocompact?: SnapshotAutocompact | null
}

/** What `harness::resume::get` says of a chat. */
export interface ResumeState {
  /** Set when it can: the agent goes on, gets the message it never had, or
   *  only held messages are sent. */
  how: 'continue' | 'resend' | 'release' | null
  /** The turn this is about, for {@link ChatBackend.resumeTurn}. */
  turnId: string | null
  /** Why not, for reasons that pass without the chat changing: a turn that
   *  is just ending, a card, a harness that is not there. */
  passing: boolean
}

/** What was picked in the composer. */
export interface PickedModel {
  model?: ModelId
  thinkingLevel?: ChatStreamOptions['thinkingLevel']
  speed?: ChatStreamOptions['speed']
}

/** With nothing picked it goes on as the last turn did. */
export interface ResumeOptions extends PickedModel {
  turnId: string | null
}

export interface ChatBackend {
  /** stable identifier used by the playground for telemetry / labels */
  readonly id: string
  stream(
    prompt: string,
    model: ModelId,
    opts?: ChatStreamOptions,
  ): AsyncGenerator<StreamEvent>
  /**
   * Watch approvals independently of a parent turn. This keeps subagent
   * approvals actionable after `harness::spawn` has returned to the parent.
   */
  watchApprovals?(
    opts: ApprovalWatchOptions,
    onEvent: (event: ApprovalStreamEvent) => void,
  ): () => void
  /**
   * Resolve a pending approval. Returns when an allowed call is over, and
   * rejects when the answer decided nothing: the request is not waiting any
   * more.
   */
  resolveApproval?(
    sessionId: string,
    functionCallId: string,
    decision: 'allow' | 'deny',
    /**
     * Filesystem access duration: sent only for filesystem_access
     * resolutions. Namespace: the held call's, which the gate requires to
     * allow a call held in another namespace. Pending at: the hold the person
     * was shown, the only one the answer settles.
     */
    opts?: {
      accessDuration?: 'once' | 'session' | 'always'
      namespace?: string
      pendingAt?: number
    },
  ): Promise<void>
  /**
   * Send a message into a session whose turn is already streaming, WITHOUT
   * opening a second stream loop. The harness queues it (`queued: true`) and
   * delivers it after the stream ends; the row then renders via session
   * events. Backends that don't support mid-stream queueing omit this and the
   * composer stays locked while streaming.
   */
  queueMessage?(
    prompt: string,
    model: ModelId,
    opts?: ChatStreamOptions,
  ): Promise<void>
  /**
   * The session's server-side message queue (`harness::status` → `queued`):
   * everything parked while the current step streams — including messages
   * from other tabs and subagent/observer notifications, not just this
   * tab's sends. With no turn running, those left are `held` or about to
   * be read; rejects when it could not be read.
   */
  listQueued?(
    sessionId: string,
    /**
     * Gets what the same answer says of the messages sent into a running turn
     * of another harness: whether its agent has read them. `onQueuedMessage`
     * rings when that changes, too.
     */
    onSteered?: (steered: SteeredMessage[]) => void,
  ): Promise<QueuedMessagePreview[]>
  /**
   * Send what the harness holds (`harness::resume_queued`);
   * resolves to how many messages that were.
   */
  resumeQueued?(sessionId: string): Promise<number>
  /** Whether a chat that stopped can go on, and how (`harness::resume::get`). */
  resumeState?(sessionId: string): Promise<ResumeState>
  /**
   * Observe what can change a `resumeState` that is `passing`, or that could
   * not be read. Also fires once by itself, for what happened before it
   * observed. Returns an unsubscribe.
   */
  onResumeChanged?(sessionId: string, onEvent: () => void): () => void
  /**
   * The person's Resume (`harness::resume`): the chat goes on where it
   * stopped, then what the harness holds is sent.
   */
  resumeTurn?(sessionId: string, options: ResumeOptions): Promise<void>
  /** Resolves once the engine can be reached: at once while it is. */
  connected?(): Promise<void>
  /**
   * Whether the harness has this message, queued or in the transcript:
   * asked when a send failed, since the message can arrive and only the
   * answer be lost. `undefined` when it cannot be told.
   */
  hasMessage?(sessionId: string, entryId: string): Promise<boolean | undefined>
  /**
   * The harness's own context accounting for the session's last generate
   * step (`harness::status` → `context`, provider-exact once usage lands).
   * `null` before the first generate; the chat then shows an estimate
   * against the model's window.
   */
  contextUsage?(sessionId: string): Promise<ContextUsageReport | null>
  /**
   * The agent's execution lists for the session (`harness::status` → `todo`,
   * written by `harness::todo`): the current one (`null` when the session
   * has none, or its harness keeps no list) and the finished ones, newest
   * first. Rejects when the read itself fails.
   */
  checklist?(sessionId: string): Promise<ChecklistState>
  /**
   * Remove a still-parked message from the server-side queue by its entry id
   * (`harness::unqueue`). Lets the composer pull a queued message back for
   * editing without the old version also draining into the transcript. A row
   * that already drained is a harmless no-op, and resolves `false` (the
   * message went to the agent). Rejects when it cannot be told where the
   * message is: it may have been taken out.
   */
  removeQueued?(sessionId: string, entryId: string): Promise<boolean>
  /**
   * Move a still-parked message to just before another one, or to the end
   * with `null` (`harness::move_queued`): the strip's drag and its send
   * next. Resolves `false` when it already went to the agent.
   */
  moveQueued?(
    sessionId: string,
    entryId: string,
    beforeEntryId: string | null,
  ): Promise<boolean>
  /**
   * Send one queued message at once (`harness::send_queued`): into the running turn,
   * or as a new one. The others stay as they are.
   */
  sendQueued?(sessionId: string, entryId: string): Promise<SentNow>
  /**
   * Hold one queued message at its place while the person edits it, or let it go on
   * (`harness::hold_queued`). Resolves to whether it is held now: `false` for `true` when
   * it has left the queue or can't be held. `editor`: the place it is open in. It goes on
   * once each place is done; without one, whoever still has it open.
   */
  holdQueued?(
    sessionId: string,
    entryId: string,
    held: boolean,
    editor?: string,
  ): Promise<boolean>
  /**
   * Put what the person picked since into the waiting messages that follow the
   * conversation's model (`harness::repick_queued`). Resolves to how many changed; rejects
   * when it is refused, and then none did.
   */
  repickQueued?(
    sessionId: string,
    picked: PickedModel & { harness?: string },
  ): Promise<number>
  /**
   * Edit a still-parked queued message in place (`harness::edit_queued`),
   * preserving its delivery position — unlike remove + re-queue, which moves
   * it to the tail. `prompt` + `attachedBlocks` rebuild the content exactly
   * as a send would.
   */
  editQueued?(
    sessionId: string,
    entryId: string,
    prompt: string,
    opts?: {
      attachedBlocks?: string[]
      attachedImages?: HarnessImageBlock[]
      attachedFiles?: PlacedFileBlock[]
    },
  ): Promise<boolean>
  /**
   * Observe `harness::on-message-queued` for a session: called when any
   * client's message parks in the server-side queue mid-stream — the signal
   * to refetch `listQueued`. Returns an unsubscribe.
   */
  onQueuedMessage?(sessionId: string, onEvent: () => void): () => void
  /**
   * Observe a session's context snapshot while a turn runs: each step's
   * `autocompact`, the value the turn froze (chat-projects §3.2.3). The
   * meter, its label and the header chip read it until the turn ends.
   * Returns an unsubscribe.
   */
  onTurnAutocompact?(
    sessionId: string,
    onValue: (value: SnapshotAutocompact) => void,
  ): () => void
  /**
   * What the harness knows about the session's question cards
   * (`harness::ask`), by question id: `true` while one still waits on the
   * person, `false` once settled. Read from `harness::ask::list` (open or
   * expired entries wait) and `harness::ask::settlements` (a card answered
   * or dismissed through the chat). A card in neither is not in the map.
   * Rejects when neither can be read.
   */
  askStates?(sessionId: string): Promise<ReadonlyMap<string, boolean>>
  /**
   * Observe `harness::on-ask` / `harness::on-ask-settled` and
   * `harness::ask::settle` for a session: the signal to refetch `askStates`. Also fires on every reconnect, since
   * events rung during an outage are gone. Returns an unsubscribe.
   */
  onAskChanged?(sessionId: string, onEvent: () => void): () => void
  /**
   * Clear a stale question card (`harness::ask::dismiss`): the harness
   * closes the ask entry as dismissed and delivers nothing, so the agent is
   * not told and no turn starts. Resolves `'no-entry'` when the ask store
   * has no entry for it (asked through an agent's own tool path): the
   * caller then records it with `settleAsk`.
   */
  dismissAsk?(
    sessionId: string,
    questionId: string,
  ): Promise<'dismissed' | 'no-entry'>
  /** Record what became of a card with no ask entry
   *  (`harness::ask::settle`), so every client shows it settled. With
   *  `turnId` (the turn that asked), a `dismissed` outcome also lets the
   *  harness clear the session's "awaiting answer" when that turn ended on
   *  the card and nothing else is open. */
  settleAsk?(
    sessionId: string,
    questionId: string,
    outcome: 'answered' | 'dismissed',
    turnId?: string,
  ): Promise<void>
  /**
   * The observers the session created — the harness's durable rows
   * (`harness::observers::list`), source-generic: the observed function
   * with its raw args and filters, delivery = notify-this-chat or
   * call-a-function. Rejects when the snapshot is unavailable; `[]` is a
   * successful empty snapshot.
   */
  listObservers?(sessionId: string): Promise<SessionObserverInfo[]>
  /**
   * Observe `harness::on-observers-changed` for a session: called when the
   * observer set or a fire count changes (an observe, a dispose from any
   * tab, a fire, expiry, GC) — the signal to refetch `listObservers`.
   * Returns an unsubscribe.
   */
  onObserversChanged?(sessionId: string, onEvent: () => void): () => void
  /**
   * Every session a live observer will notify (`harness::observers::waiting`),
   * keyed by session id: the chat list marks a finished chat with one as
   * waiting on an observation. Rejects when the snapshot is unavailable.
   */
  listWaitingSessions?(): Promise<Map<string, ObserverWaiting>>
  /**
   * `harness::on-observers-changed` for every session (plus one catch-up call
   * per reconnect) — the signal to refetch `listWaitingSessions`.
   */
  onAnyObserversChanged?(onEvent: () => void): () => void
  /**
   * Every session with something that waits on the person
   * (`harness::needs-you::list`), keyed by session id. Rejects when the
   * snapshot is unavailable.
   */
  listNeedsYou?(): Promise<Map<string, ChatNeed>>
  /**
   * `harness::on-needs-you` for every session (plus one catch-up call per
   * reconnect): the signal to refetch `listNeedsYou`.
   */
  onNeedsYouChanged?(onEvent: () => void): () => void
  /**
   * Remove one observer via `harness::observers::dispose` (the engine
   * observer AND the durable record; an engine-only dispose would orphan
   * the record and strand the owner's active observer).
   */
  disposeObserver?(observerId: string, sessionId: string): Promise<void>
  /**
   * Server-side cancel of the session's in-flight turn (`harness::stop`).
   * The client-side AbortSignal only stops rendering; without this the
   * harness keeps running the turn to completion.
   */
  abortRun?(sessionId: string): Promise<void>
  /**
   * Stop that leaves the queue where it is, `held` (`harness::stop_and_hold`).
   * `onTheirWay`: entry ids of messages whose send has not answered yet; they
   * are held when they arrive. Only with `stopAndHold` (`useChatCapabilities`).
   * Resolves to false when the turn is stopped but the queue is not held.
   */
  stopAndHold?(sessionId: string, onTheirWay: string[]): Promise<boolean>
  /** Read-only, server-budgeted preview; never calls a summarizer or writes history. */
  previewModelSwitch?(
    sessionId: string,
    model: ModelId,
    thinkingLevel?: string,
  ): Promise<{ needsCompaction: boolean; tokens: number; usable: number }>
  /**
   * Compacts the conversation and resolves with the outcome (the model switch
   * waits on it). Server-backed sessions compact on the harness; a local
   * backend compacts its own transcript and uses `contextWindow` as the
   * budget. `instructions` is one-shot guidance for the summariser on what to
   * keep, drop, or emphasise.
   */
  compactSession?(
    sessionId: string,
    model: ModelId,
    contextWindow?: number,
    instructions?: string,
  ): Promise<CompactResult>
  /**
   * `/compact` typed in the chat, for a server-backed session: the text goes
   * through `harness::send`, which runs it as a compaction instead of a turn
   * and reports start and outcome to every client watching the session.
   * Resolves once accepted; `messageId` is the send's idempotency key. `queued`: the
   * agent works, and the command waits its turn.
   */
  sendCompactCommand?(
    sessionId: string,
    model: ModelId,
    text: string,
    messageId: string,
  ): Promise<{ queued: boolean }>
  /**
   * Sends a plain `/clear` (`capabilities.clear`): the agent sees nothing that
   * was said before it. Resolves to whether it waits in the queue, and rejects
   * with the harness's reason when it is refused. `key` is its idempotency
   * key: asked again with the same one, it does nothing.
   */
  clearSession?(sessionId: string, key: string): Promise<boolean>
  /**
   * `harness::switch` between turns. A refusal carries the harness's
   * sentence, shown as is.
   */
  switchHarness?(
    sessionId: string,
    harness: string,
  ): Promise<HarnessSwitchResult>
}
