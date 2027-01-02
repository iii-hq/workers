/**
 * iii-browser-sdk + harness turn kickoff. Deployment permission rules live in
 * the `approval-gate` configuration entry; the console derives the harness
 * structural floor from those rules on each send. The harness assembles the
 * identity prompt when `system_prompt` is omitted.
 *
 * Transcript content (tokens, message snapshots, function-call cards, results)
 * renders from session-manager events reconciled by the conversations layer
 * (lib/sessions/*). This stream carries only the ephemeral turn surface the
 * console observes from the harness and approval-gate: pending approvals
 * (approval::on-pending-*), stop-reason notices, and the turn-over signal
 * (harness::on-turn-completed).
 */

import { errorCode } from '@iii-dev/console-ui/format'
import type {
  ChecklistItem,
  ChecklistState,
  FinishedChecklist,
} from '@/components/chat/checklist/checklist'
import { readMarks, readsMarks, writeMarks } from '@/lib/attachments/marks'
import { type PlacedFileBlock, placeBlocks } from '@/lib/attachments/placement'
import { parseSnapshotAutocompact } from '@/lib/autocompact'
import { parseCatalogModelKey } from '@/lib/catalog-model-key'
import {
  CONNECTION_LOST,
  isConnectionLost,
  isNotConnected,
  readOnReturn,
} from '@/lib/engine-return'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { newMessageId, newSessionId } from '@/lib/session-id'
import { fetchTranscript, fetchTranscriptRange } from '@/lib/sessions/api'
import { whenConnected } from '@/lib/when-connected'
import { type ModelId, SPEED_STANDARD, THINKING_LOWEST } from '@/types/chat'
import type { PendingApprovalRecord } from '@/types/iii-agent-event'
import {
  acceptPendingApprovalRevision,
  listPendingApprovals,
  pendingApprovalKey,
  startApprovalEventsSubscription,
} from './approval-events-live'
import { loadApprovalGateDefaults } from './approval-gate-config'
import { onTurnAutocompact } from './autocompact'
import { compactionWindow, latestCompactionAnchor } from './compaction-window'
import {
  getTurnStatus,
  type HarnessFunctionPolicy,
  type HarnessImageBlock,
  type HarnessQueuedMessage,
  type HarnessSendRequest,
  type HarnessStatusReport,
  type HarnessThinkingLevel,
  isObserving,
  isTurnActive,
  predictedUserEntryId,
  sendTurn,
  stopTurn,
  toSkillOptions,
  toSystemPromptOptions,
} from './harness-send'
import { listNeedsYou, startNeedsYouSubscription } from './needs-you'
import {
  disposeSessionObserver,
  listSessionObservers,
  listWaitingSessions,
  type SessionObserverInfo,
} from './observers'
import { parseProjectError } from './projects'
import {
  isTerminalSource,
  type TurnSourceEvent,
  translateTurnSource,
} from './translate'
import {
  startAnyObserversChangedSubscription,
  startAskEventsSubscription,
  startObserversChangedSubscription,
  startQueuedEventsSubscription,
  startTurnEventsSubscription,
} from './turn-events-live'
import type {
  ApprovalStreamEvent,
  ApprovalWatchOptions,
  ChatBackend,
  ChatStreamOptions,
  CompactResult,
  ContextUsageReport,
  HarnessSwitchResult,
  QueuedMessagePreview,
  StreamEvent,
} from './types'

interface RunParams {
  provider: string
  model: string
}

/**
 * The chat composer is a general-purpose agent surface: expose the whole bus
 * via `agent_call`. When approval-gate configuration is unavailable, this
 * fallback keeps registration and other control-plane functions hidden while
 * allowing updates to already-registered configuration entries.
 */
export const FALLBACK_FUNCTION_POLICY: HarnessFunctionPolicy = {
  allow: ['*'],
  deny: [
    'approval::*',
    'configuration::register',
    // Atomic register/seed twin — same schema/seed power under a new name.
    'configuration::ensure',
    'shell::workspace::*',
  ],
  expose: 'agent_call',
}

export function toHarnessSendError(err: unknown): Error {
  return err instanceof Error ? err : new Error(errText(err))
}

export function resolveRunParams(model: ModelId): RunParams {
  const parsed = parseCatalogModelKey(model)
  if (parsed) {
    return { provider: parsed.provider, model: parsed.id }
  }
  const provider = model.startsWith('claude')
    ? 'anthropic'
    : model.startsWith('gemini')
      ? 'gemini'
      : 'openai'
  return { provider, model }
}

/** Generic compatibility value for providers that consume `thinking_level`. */
export function toThinkingLevel(
  level: ChatStreamOptions['thinkingLevel'],
): HarnessThinkingLevel | undefined {
  switch (level) {
    case 'off':
    case 'minimal':
    case 'low':
    case 'medium':
    case 'high':
    case 'xhigh':
      return level
    default:
      return undefined
  }
}

/**
 * Exact model-native effort, routed only to the selected provider. `default`
 * sends `{}`: the harness keeps a session's prior effort when a send names
 * none, so choosing Default must reset explicitly.
 *
 * `speed` rides in the same slice (`{ speed: 'fast' }`) and is the
 * provider's to map onto its own priority route. It is passed only for a
 * model that advertises speed tiers, and then the slice is always explicit
 * (`{}` at Standard with no effort) so the harness never carries a previous
 * turn's Fast forward.
 */
export function toProviderOptions(
  provider: string,
  effort: ChatStreamOptions['thinkingLevel'],
  speed?: ChatStreamOptions['speed'],
): Record<string, unknown> | undefined {
  const native =
    effort &&
    effort !== 'default' &&
    // `off` is a harness level, not a provider-native effort string: each
    // provider maps it to its own switch (or warns), so nothing rides here.
    effort !== 'off' &&
    // The harness resolves `lowest` itself (see toReasoningPreset).
    effort !== THINKING_LOWEST
      ? effort
      : undefined
  if (speed !== undefined) {
    const slice: Record<string, unknown> = {
      ...(native ? { reasoning_effort: native } : {}),
      ...(speed !== SPEED_STANDARD ? { speed } : {}),
    }
    return Object.keys(slice).length > 0 ? { [provider]: slice } : {}
  }
  if (!effort) return undefined
  if (effort === 'default') return {}
  return native ? { [provider]: { reasoning_effort: native } } : undefined
}

/** `lowest` asks the harness to choose the model's lowest effort. */
export function toReasoningPreset(
  effort: ChatStreamOptions['thinkingLevel'],
): 'lowest' | undefined {
  return effort === THINKING_LOWEST ? 'lowest' : undefined
}

/** Build `harness::send` `options.metadata` for filesystem scope. */
export function buildTurnMetadata(
  sessionId: string,
  messageId: string,
  workingDir?: string | null,
): Record<string, unknown> {
  return {
    session_id: sessionId,
    message_id: messageId,
    ...(workingDir ? { fs_scope: { root: workingDir } } : {}),
  }
}

/**
 * The wire message for a user send: a plain string when there are no
 * attachment blocks (keeps the payload byte-identical for the common case),
 * else the structured `{ role, content }` form with the `#file(...)`
 * mention expansions appended. Shared by the send/queue path and the
 * edit-queued path so an edit rebuilds content exactly as the original did.
 */
export function buildMessageInput(
  prompt: string,
  attachedBlocks: string[],
  attachedImages: HarnessImageBlock[] = [],
  attachedFiles: PlacedFileBlock[] = [],
  marks = false,
) {
  if (
    attachedBlocks.length === 0 &&
    attachedImages.length === 0 &&
    attachedFiles.length === 0
  ) {
    return prompt
  }
  // With `marks` the words say where an attachment's chip sat (marks.ts). Else
  // it goes between the text blocks at that point, a picture right behind its
  // reference: the transcript keeps where it was (placement.ts), and the model
  // sees each picture where it is spoken of.
  const marked = marks
    ? writeMarks(prompt, attachedFiles, attachedImages)
    : { prompt, files: attachedFiles, rest: attachedImages }
  const { lead, rest } = placeBlocks(marked.prompt, marked.files, marked.rest)
  return {
    role: 'user' as const,
    content: [
      // The sentence stays together, then what was read from its files. What
      // has no place goes last.
      ...lead,
      ...attachedBlocks.map((text) => ({ type: 'text' as const, text })),
      ...rest,
    ],
    timestamp: Date.now(),
  }
}

/**
 * Assemble the `harness::send` request shared by the stream kickoff and the
 * mid-stream queue path — model/provider resolution, thinking level, the
 * approval-gate structural floor, and the string-sugar vs structured message
 * form.
 */
async function buildSendRequest(
  prompt: string,
  model: ModelId,
  sessionId: string,
  messageId: string,
  opts?: ChatStreamOptions,
): Promise<HarnessSendRequest> {
  if (opts?.sideChatLocked)
    return buildLockedSendRequest(prompt, sessionId, messageId, opts)
  const { provider, model: modelId } = resolveRunParams(model)
  const thinkingLevel = toThinkingLevel(opts?.thinkingLevel)
  const providerOptions = toProviderOptions(
    provider,
    opts?.thinkingLevel,
    opts?.speed,
  )
  const reasoning = toReasoningPreset(opts?.thinkingLevel)

  let functionPolicy = FALLBACK_FUNCTION_POLICY
  try {
    functionPolicy = (await loadApprovalGateDefaults()).functionPolicy
  } catch (err) {
    if (import.meta.env.DEV) {
      console.warn(
        '[real-backend] approval-gate config unavailable; using fallback policy',
        err,
      )
    }
  }

  const message = buildMessageInput(
    prompt,
    opts?.attachedBlocks ?? [],
    opts?.attachedImages ?? [],
    opts?.attachedFiles ?? [],
    readsMarks(opts?.harness),
  )

  return {
    session_id: sessionId,
    message,
    model: modelId,
    provider,
    idempotency_key: messageId,
    ...(opts?.harness ? { harness: opts.harness } : {}),
    session: { metadata: { surface: 'console' } },
    options: {
      functions: functionPolicy,
      ...(opts?.agent ? { agent: opts.agent } : {}),
      ...toSystemPromptOptions(opts?.systemPrompt),
      ...toSkillOptions(opts?.skills),
      ...(thinkingLevel ? { thinking_level: thinkingLevel } : {}),
      ...(providerOptions ? { provider_options: providerOptions } : {}),
      ...(reasoning ? { reasoning } : {}),
      metadata: buildTurnMetadata(sessionId, messageId, opts?.workingDir),
    },
  }
}

/**
 * A side chat's send on an engine with side chats: the message and the
 * tracing ids only. Everything the lock holds is left out, so the harness
 * fills it from the lock (and the first request reads the conversation's
 * prompt cache).
 */
export function buildLockedSendRequest(
  prompt: string,
  sessionId: string,
  messageId: string,
  opts?: ChatStreamOptions,
): HarnessSendRequest {
  return {
    session_id: sessionId,
    message: buildMessageInput(
      prompt,
      opts?.attachedBlocks ?? [],
      opts?.attachedImages ?? [],
      opts?.attachedFiles ?? [],
      readsMarks(opts?.harness),
    ),
    idempotency_key: messageId,
    session: { metadata: { surface: 'console' } },
    options: {
      metadata: { session_id: sessionId, message_id: messageId },
    },
  }
}

/**
 * Mid-stream send (MOT-3837): the turn is already streaming, so just call
 * `harness::send` — the harness queues the message and delivers it after the
 * stream ends. No second stream loop: the live one keeps rendering, and the
 * queued row lands via session events on drain.
 */
async function realQueueMessage(
  prompt: string,
  model: ModelId,
  opts?: ChatStreamOptions,
): Promise<void> {
  const client = await getIiiClient()
  const sessionId = opts?.sessionId ?? newSessionId()
  const messageId = opts?.messageId ?? newMessageId()
  const req = await buildSendRequest(prompt, model, sessionId, messageId, opts)
  await answerOf(messageId, sendTurn(client, req))
}

/**
 * Keep the approval inbox live for a displayed conversation, rather than only
 * for the duration of its current parent turn. `harness::spawn` can return
 * before its child reaches the gate, so turn-scoped watchers miss that event.
 */
function realWatchApprovals(
  opts: ApprovalWatchOptions,
  onEvent: (event: ApprovalStreamEvent) => void,
): () => void {
  if (opts.approvalGateAvailable === false) return () => {}

  let disposed = false
  let stop = () => {}
  const seenPending = new Map<string, PendingApprovalRecord>()
  const emit = (event: TurnSourceEvent) => {
    if (disposed) return
    for (const streamEvent of translateTurnSource(event)) {
      if (
        streamEvent.kind === 'fcall-start' ||
        streamEvent.kind === 'fcall-approval-cleared'
      ) {
        onEvent(streamEvent)
      }
    }
  }

  void getIiiClient()
    .then((client) => {
      if (disposed) return
      const matcher: NonNullable<
        ApprovalWatchOptions['approvalSessionMatcher']
      > =
        opts.approvalSessionMatcher ??
        ((event: { session_id: string }) => event.session_id === opts.sessionId)
      const subscriptionSessionId = opts.approvalSessionMatcher
        ? undefined
        : opts.sessionId
      const waiting = new Map<string, PendingApprovalRecord>()
      /** Whether it is news: another one, or a later stage of it. */
      const emitPending = (record: PendingApprovalRecord): boolean => {
        if (!matcher(record)) return false
        if (!acceptPendingApprovalRevision(seenPending, record)) return false
        waiting.set(pendingApprovalKey(record), record)
        emit({ kind: 'approval-created', record })
        return true
      }
      const settled = (key: string) => {
        waiting.delete(key)
        seenPending.delete(key)
      }
      // What an event told during a read is newer than the read's answer.
      let reading: Map<string, 'asked' | 'answered'> | undefined

      const offEvents = startApprovalEventsSubscription(
        client,
        subscriptionSessionId,
        {
          onCreated: (record) => {
            // One that was known already says nothing new.
            if (!emitPending(record)) return
            reading?.set(pendingApprovalKey(record), 'asked')
          },
          onResolved: (event) => {
            if (matcher(event)) {
              const key = pendingApprovalKey(event)
              reading?.set(key, 'answered')
              settled(key)
              emit({ kind: 'approval-resolved', event })
            }
          },
        },
      )
      const recover = async () => {
        // Only what waited before the read: one that comes in during it is
        // not in the answer yet.
        const before = [...waiting]
        const told = new Map<string, 'asked' | 'answered'>()
        reading = told
        try {
          const records = await listPendingApprovals(
            client,
            subscriptionSessionId,
            (page) => {
              if (disposed || reading !== told) return
              for (const record of page) {
                const key = pendingApprovalKey(record)
                const shown = waiting.get(key)
                const isOld =
                  told.get(key) === 'answered' ||
                  (shown && shown.pending_at > record.pending_at)
                if (!isOld) emitPending(record)
              }
            },
          )
          if (disposed || reading !== told) return
          const still = new Set(records.map(pendingApprovalKey))
          for (const [key, record] of before) {
            if (still.has(key) || told.has(key)) continue
            // Answered elsewhere while this page was away. What came of it
            // is in the transcript.
            settled(key)
            onEvent({
              kind: 'fcall-approval-cleared',
              functionCallId: record.function_call_id,
              running: false,
            })
          }
        } finally {
          if (reading === told) reading = undefined
        }
      }
      const failed = (err: unknown) => {
        if (import.meta.env.DEV) {
          console.warn('[real-backend] approval::list-pending recovery', err)
        }
      }
      const offReturned = readOnReturn(recover, () => {}, failed)
      stop = () => {
        offReturned()
        offEvents()
      }
      void recover().catch(failed)
    })
    .catch((err) => {
      if (import.meta.env.DEV) {
        console.warn('[real-backend] approval watcher unavailable', err)
      }
    })

  return () => {
    disposed = true
    stop()
  }
}

async function* realStream(
  prompt: string,
  model: ModelId,
  opts?: ChatStreamOptions,
): AsyncGenerator<StreamEvent> {
  const signal = opts?.signal
  const client = await getIiiClient()
  const sessionId = opts?.sessionId ?? newSessionId()
  const messageId = opts?.messageId ?? newMessageId()
  // The `approval::*` functions live on the optional standalone approval-gate
  // worker. When it's absent, skip every approval observer / read so we
  // don't observe or call functions nobody hosts.
  const approvalGateAvailable = opts?.approvalGateAvailable !== false
  const approvalSessionMatcher =
    opts?.approvalSessionMatcher ?? ((event) => event.session_id === sessionId)
  const approvalSubscriptionSessionId = opts?.approvalSessionMatcher
    ? undefined
    : sessionId

  const queue: TurnSourceEvent[] = []
  let resolveNext: (() => void) | null = null
  const wake = () => {
    const r = resolveNext
    resolveNext = null
    r?.()
  }
  const push = (event: TurnSourceEvent) => {
    queue.push(event)
    wake()
  }

  // Dedupe pending approvals seen by both the catch-up read and the live
  // observer (at-least-once, and the two can race on start).
  const seenPending = new Set<string>()
  const pushPending = (
    approvalSessionId: string,
    functionCallId: string,
    event: TurnSourceEvent,
  ) => {
    const key = `${approvalSessionId}:${functionCallId}`
    if (seenPending.has(key)) return
    seenPending.add(key)
    push(event)
  }

  const stopTurnEvents = startTurnEventsSubscription(client, sessionId, {
    onCompleted: (event) => push({ kind: 'turn-completed', event }),
    onStarted: (event) => push({ kind: 'turn-started', event }),
  })
  const stopApprovalEvents = opts?.approvalEventsExternallyManaged
    ? () => {}
    : approvalGateAvailable
      ? startApprovalEventsSubscription(client, approvalSubscriptionSessionId, {
          onCreated: (record) => {
            if (!approvalSessionMatcher(record)) return
            pushPending(record.session_id, record.function_call_id, {
              kind: 'approval-created',
              record,
            })
          },
          onResolved: (event) => {
            if (approvalSessionMatcher(event)) {
              push({ kind: 'approval-resolved', event })
            }
          },
        })
      : () => {}

  // The turn may have ended while the connection was gone, and its last event
  // with it. Only once the send was answered: before, the status is of an
  // earlier turn. How it ended is in the transcript.
  let sent = false
  const offReturned = readOnReturn(
    async () => (sent ? getTurnStatus(client, sessionId) : null),
    (status) => {
      if (!status?.turn_id || isTurnActive(status.status)) return
      // Ours may still be waiting its turn.
      if (status.queued?.length) return
      // A turn that observes goes on when it is notified.
      if (isObserving(status)) return
      push({
        kind: 'turn-completed',
        event: {
          session_id: sessionId,
          turn_id: status.turn_id,
          status: status.status === 'cancelled' ? 'cancelled' : 'completed',
          timestamp: Date.now(),
        },
      })
    },
  )

  const onAbort = () => wake()
  signal?.addEventListener('abort', onAbort, { once: true })

  let kickoffError: Error | null = null
  let kickoffCode: string | undefined
  try {
    // Reconnect recovery: rebuild any pending-approval cards a prior turn left
    // held (e.g. resending after a reload). Best-effort; skipped without the gate.
    if (!opts?.approvalEventsExternallyManaged && approvalGateAvailable) {
      void listPendingApprovals(
        client,
        approvalSubscriptionSessionId,
        (records) => {
          for (const record of records) {
            if (!approvalSessionMatcher(record)) continue
            pushPending(record.session_id, record.function_call_id, {
              kind: 'approval-created',
              record,
            })
          }
        },
      ).catch((err) => {
        if (import.meta.env.DEV) {
          console.warn('[real-backend] approval::list-pending recovery', err)
        }
      })
    }

    // Kick off (or steer) the turn. A turn already running for this session
    // folds the message in (merge/queue) rather than rejecting — no busy error.
    const sendRequest = await buildSendRequest(
      prompt,
      model,
      sessionId,
      messageId,
      opts,
    )
    void answerOf(messageId, sendTurn(client, sendRequest))
      .then((response) => {
        sent = true
        push({ kind: 'send-resolved', response })
      })
      .catch((err) => {
        kickoffError = toHarnessSendError(err)
        kickoffCode = isConnectionLost(err) ? CONNECTION_LOST : errorCode(err)
        if (import.meta.env.DEV) {
          console.warn('[real-backend] harness::send failed', err)
        }
        // After a Stop nobody reads this stream any more.
        if (signal?.aborted) opts?.onSendFailed?.(kickoffError)
        wake()
      })

    while (true) {
      if (signal?.aborted) return
      if (kickoffError) {
        const err = kickoffError as Error
        yield {
          kind: 'stop-reason',
          reason: 'error',
          message: `harness::send failed — ${err.message}`,
          ...(kickoffCode ? { code: kickoffCode } : {}),
        }
        yield { kind: 'assistant-end' }
        return
      }
      while (queue.length === 0 && !kickoffError && !signal?.aborted) {
        await new Promise<void>((resolve) => {
          resolveNext = resolve
        })
      }
      if (signal?.aborted) return
      if (kickoffError) continue
      const event = queue.shift()
      if (!event) continue
      for (const streamEvent of translateTurnSource(event)) {
        yield streamEvent
      }
      if (isTerminalSource(event)) return
    }
  } finally {
    signal?.removeEventListener('abort', onAbort)
    offReturned()
    stopTurnEvents()
    stopApprovalEvents()
  }
}

/**
 * The session's server-side message queue: `harness::status` → `queued` rows
 * mapped to previews keyed by their eventual transcript entry id. Includes
 * messages queued by other tabs and subagent/observer notifications. A read
 * that fails rejects: a queue nobody could read is not an empty one.
 */
async function realListQueued(
  sessionId: string,
): Promise<QueuedMessagePreview[]> {
  const client = await getIiiClient()
  const status = await getTurnStatus(client, sessionId)
  return (status?.queued ?? []).map((row) => ({
    id: row.entry_id,
    text: queuedText(row.message.content),
    queuedAt: row.queued_at,
    channel: row.channel,
    origin: row.origin,
  }))
}

/** Messages whose send lost its answer to a break in the connection. */
const lostAnswers = new Set<string>()
/** Messages that never left this page: there was no connection. */
const neverSent = new Set<string>()

/** `sent`, and remembers `messageId` when only its answer may be lost. */
async function answerOf<T>(messageId: string, sent: Promise<T>): Promise<T> {
  try {
    return await sent
  } catch (err) {
    if (errorCode(err) === 'TIMEOUT')
      lostAnswers.add(predictedUserEntryId(messageId))
    if (isNotConnected(err)) neverSent.add(predictedUserEntryId(messageId))
    throw err
  }
}

/** How often a message with a lost answer is looked for, and how far apart. */
const LOST_ANSWER_TRIES = 5
const LOST_ANSWER_AGAIN_MS = 2_000

/**
 * Whether the harness has the message. After a break it may still be at work
 * on it (it reads the agent and the folder's rules before it writes the
 * message down), so "nobody wrote it" counts only when it stays that way.
 */
async function realHasMessage(
  sessionId: string,
  entryId: string,
): Promise<boolean | undefined> {
  if (neverSent.delete(entryId)) return false
  const tries = lostAnswers.has(entryId) ? LOST_ANSWER_TRIES : 1
  let there: boolean | undefined
  for (let asked = 0; asked < tries; asked += 1) {
    if (asked > 0)
      await new Promise((resolve) => setTimeout(resolve, LOST_ANSWER_AGAIN_MS))
    there = await isMessageThere(sessionId, entryId)
    if (there !== false) break
  }
  lostAnswers.delete(entryId)
  return there
}

async function realConnected(): Promise<void> {
  await whenConnected(await getIiiClient())
}

/** The words of a waiting message. A file's mark is none of them. */
export function queuedText(
  content: HarnessQueuedMessage['message']['content'] = [],
): string {
  const files = content.flatMap((b) => {
    const id = b.type === 'file' ? b.attachment_id : undefined
    return id ? [{ id, attachmentId: id, name: '', size: 0, type: '' }] : []
  })
  const words = content
    .filter((b) => b.type === 'text' && typeof b.text === 'string')
    .map((b) => b.text)
    .join('\n')
  return readMarks(words, files).text
}

/**
 * The queue first, then the transcript: a message only ever moves that way,
 * so one that moves in between is still found.
 */
async function isMessageThere(
  sessionId: string,
  entryId: string,
): Promise<boolean | undefined> {
  const timeoutMs = 5_000
  try {
    const client = await getIiiClient()
    const status = await client.call<HarnessStatusReport | null>(
      'harness::status',
      { session_id: sessionId, verbose: true },
      { timeoutMs },
    )
    if (status?.queued?.some((row) => row.entry_id === entryId)) return true
    await fetchTranscriptRange(
      sessionId,
      { entryIds: [entryId] },
      { timeoutMs },
    )
    return true
  } catch (err) {
    const reason = errText(err)
    // Nobody wrote it; on another branch, somebody did.
    if (reason.includes('session/entry_not_found')) return false
    if (reason.includes('session/invalid_cursor')) return true
    return undefined
  }
}

/**
 * `harness::status` → `context`: what the last request actually cost, the
 * input budget it was fit into, and what was left, from the harness's own
 * accounting. `null` before the first generate (or without a turn record).
 */
async function realContextUsage(
  sessionId: string,
): Promise<ContextUsageReport | null> {
  const client = await getIiiClient()
  const status = await getTurnStatus(client, sessionId).catch(() => null)
  const context = status?.context
  if (!context) return null
  const { total, usable, free } = context
  if (
    typeof total !== 'number' ||
    typeof usable !== 'number' ||
    typeof free !== 'number'
  )
    return null
  const autocompact = parseSnapshotAutocompact(context.autocompact)
  return { total, usable, free, ...(autocompact ? { autocompact } : {}) }
}

const CHECKLIST_STATUSES = new Set(['pending', 'in_progress', 'completed'])
const nonEmpty = (v: unknown): v is string =>
  typeof v === 'string' && v.length > 0

/** The well-formed steps of a wire list; none when it is not an array. */
function checklistItems(raws: unknown): ChecklistItem[] {
  if (!Array.isArray(raws)) return []
  const items: ChecklistItem[] = []
  for (const raw of raws as unknown[]) {
    if (!raw || typeof raw !== 'object') continue
    const { label, status, group, detail } = raw as Record<string, unknown>
    if (!nonEmpty(label) || !CHECKLIST_STATUSES.has(status as string)) continue
    items.push({
      label,
      status: status as ChecklistItem['status'],
      ...(nonEmpty(group) ? { group } : {}),
      ...(nonEmpty(detail) ? { detail } : {}),
    })
  }
  return items
}

/**
 * `harness::status` → `todo`: the agent's current list and the lists it
 * finished. Read defensively, keeping only well-formed steps; a list left
 * with no step is none. A harness that sends no `finished` has none. A
 * failed read rejects, so the view keeps the lists it has.
 */
async function realChecklist(sessionId: string): Promise<ChecklistState> {
  const client = await getIiiClient()
  const status = await getTurnStatus(client, sessionId)
  const todo = status?.todo
  const items = checklistItems(todo?.items)
  const finished: FinishedChecklist[] = []
  const lists: unknown = todo?.finished
  for (const raw of Array.isArray(lists) ? (lists as unknown[]) : []) {
    if (!raw || typeof raw !== 'object') continue
    const at = (raw as { finished_at_ms?: unknown }).finished_at_ms
    const done = checklistItems((raw as { items?: unknown }).items)
    if (typeof at !== 'number' || !Number.isFinite(at) || done.length === 0)
      continue
    finished.push({ items: done, finishedAt: at })
  }
  return {
    list: items.length > 0 ? { items } : null,
    // The wire is oldest first; the pane lists the newest first.
    finished: finished.reverse(),
  }
}

/** `harness::unqueue` — pull a still-parked message back out of the queue.
 *  `false` when it was no longer parked (it already went to the agent). */
async function realRemoveQueued(
  sessionId: string,
  entryId: string,
): Promise<boolean> {
  const client = await getIiiClient()
  const res = await client.call<{ removed?: boolean } | null>(
    'harness::unqueue',
    { session_id: sessionId, entry_id: entryId },
  )
  return res?.removed !== false
}

/** `harness::move_queued` — reorder a still-parked message (before another
 *  row, or to the end). `false` when it was no longer parked. */
async function realMoveQueued(
  sessionId: string,
  entryId: string,
  beforeEntryId: string | null,
): Promise<boolean> {
  const client = await getIiiClient()
  const res = await client.call<{ moved?: boolean } | null>(
    'harness::move_queued',
    {
      session_id: sessionId,
      entry_id: entryId,
      ...(beforeEntryId ? { before_entry_id: beforeEntryId } : {}),
    },
  )
  return res?.moved === true
}

/**
 * `harness::edit_queued` — replace a still-parked message's content in place,
 * preserving its queue position. Rebuilds the message the same way a send
 * does (string sugar, or structured with `#file(...)` expansions).
 */
async function realEditQueued(
  sessionId: string,
  entryId: string,
  prompt: string,
  opts?: {
    attachedBlocks?: string[]
    attachedImages?: HarnessImageBlock[]
    attachedFiles?: PlacedFileBlock[]
  },
): Promise<void> {
  const client = await getIiiClient()
  await client.call('harness::edit_queued', {
    session_id: sessionId,
    entry_id: entryId,
    message: buildMessageInput(
      prompt,
      opts?.attachedBlocks ?? [],
      opts?.attachedImages ?? [],
      opts?.attachedFiles ?? [],
    ),
  })
}

/**
 * `harness::on-message-queued` observer: called when any client's message
 * parks in the queue mid-stream. Sync-return unsubscribe over the async
 * client bootstrap — if disposed before the client resolves, never binds.
 */
function realOnQueuedMessage(
  sessionId: string,
  onEvent: () => void,
): () => void {
  let disposed = false
  let off: (() => void) | null = null
  let offConn: (() => void) | null = null
  getIiiClient()
    .then((client) => {
      if (disposed) return
      off = startQueuedEventsSubscription(client, sessionId, () => onEvent())
      // What was queued while the connection was down rang nobody.
      offConn = client.addConnectionStateListener((state) => {
        if (state === 'connected') onEvent()
      })
    })
    .catch(() => {})
  return () => {
    disposed = true
    off?.()
    offConn?.()
  }
}

/**
 * `harness::on-observers-changed` observer: the doorbell to refetch
 * `listObservers`. Same sync-return-over-async-bootstrap shape as
 * `realOnQueuedMessage`, plus a reconnect reseed: the SDK replays observers
 * on reconnect, but doorbells rung during the outage are gone, so every
 * `connected` transition fires one catch-up event (the same repair TracesV2
 * uses).
 */
function realOnObserversChanged(
  sessionId: string,
  onEvent: () => void,
): () => void {
  let disposed = false
  let off: (() => void) | null = null
  let offConn: (() => void) | null = null
  getIiiClient()
    .then((client) => {
      if (disposed) return
      off = startObserversChangedSubscription(client, sessionId, () =>
        onEvent(),
      )
      offConn = client.addConnectionStateListener((state) => {
        if (state === 'connected') onEvent()
      })
    })
    .catch(() => {})
  return () => {
    disposed = true
    off?.()
    offConn?.()
  }
}

/** A doorbell for every session, with the same reconnect catch-up as
 *  `realOnObserversChanged`. */
function everySessionDoorbell(
  start: (
    client: Awaited<ReturnType<typeof getIiiClient>>,
    onEvent: () => void,
  ) => () => void,
): (onEvent: () => void) => () => void {
  return (onEvent) => {
    let disposed = false
    let off: (() => void) | null = null
    let offConn: (() => void) | null = null
    getIiiClient()
      .then((client) => {
        if (disposed) return
        off = start(client, onEvent)
        offConn = client.addConnectionStateListener((state) => {
          if (state === 'connected') onEvent()
        })
      })
      .catch(() => {})
    return () => {
      disposed = true
      off?.()
      offConn?.()
    }
  }
}

const realOnAnyObserversChanged = everySessionDoorbell(
  startAnyObserversChangedSubscription,
)

const realOnNeedsYouChanged = everySessionDoorbell(startNeedsYouSubscription)

async function realListNeedsYou() {
  return listNeedsYou(await getIiiClient())
}

async function realListWaitingSessions() {
  return listWaitingSessions(await getIiiClient())
}

/** States of a `harness::ask` entry that still wait on the person. */
const AWAITING_ASK_STATES = new Set(['open', 'expired'])

type AskListReply = {
  entries?: { session_id?: unknown; question_id?: unknown; state?: unknown }[]
  cursor?: unknown
} | null

/** `harness::ask::list` for one session, every page: question id → waiting. */
async function readAskEntries(
  client: Awaited<ReturnType<typeof getIiiClient>>,
  sessionId: string,
): Promise<Map<string, boolean>> {
  const states = new Map<string, boolean>()
  let cursor: string | undefined
  do {
    const reply = await client.call<AskListReply>('harness::ask::list', {
      session_id: sessionId,
      limit: 200,
      ...(cursor ? { cursor } : {}),
    })
    if (!reply || !Array.isArray(reply.entries)) {
      throw new Error('Could not read the session’s questions.')
    }
    for (const entry of reply.entries) {
      if (
        entry.session_id === sessionId &&
        typeof entry.question_id === 'string' &&
        typeof entry.state === 'string'
      ) {
        states.set(entry.question_id, AWAITING_ASK_STATES.has(entry.state))
      }
    }
    cursor =
      typeof reply.cursor === 'string' && reply.cursor
        ? reply.cursor
        : undefined
  } while (cursor)
  return states
}

/** `harness::ask::settlements`: the cards settled through the chat. */
async function readAskSettlements(
  client: Awaited<ReturnType<typeof getIiiClient>>,
  sessionId: string,
): Promise<Set<string>> {
  const reply = await client.call<{
    settlements?: { question_id?: unknown }[]
  } | null>('harness::ask::settlements', { session_id: sessionId })
  if (!reply || !Array.isArray(reply.settlements)) {
    throw new Error('Could not read the session’s settled questions.')
  }
  const settled = new Set<string>()
  for (const row of reply.settlements) {
    if (typeof row.question_id === 'string') settled.add(row.question_id)
  }
  return settled
}

/**
 * Which of the session's question cards still wait on the person. An entry
 * in the ask store is the truth; a card without one (asked through an
 * agent's own tool path) is settled once a settlement row names it.
 */
async function realAskStates(
  sessionId: string,
): Promise<ReadonlyMap<string, boolean>> {
  const client = await getIiiClient()
  const [entries, settlements] = await Promise.allSettled([
    readAskEntries(client, sessionId),
    readAskSettlements(client, sessionId),
  ])
  if (entries.status === 'rejected' && settlements.status === 'rejected') {
    throw entries.reason
  }
  const states =
    entries.status === 'fulfilled' ? entries.value : new Map<string, boolean>()
  if (settlements.status === 'fulfilled') {
    for (const id of settlements.value) {
      if (!states.has(id)) states.set(id, false)
    }
  }
  return states
}

async function realDismissAsk(
  sessionId: string,
  questionId: string,
): Promise<'dismissed' | 'no-entry'> {
  const client = await getIiiClient()
  const entries = await readAskEntries(client, sessionId)
  const waiting = entries.get(questionId)
  if (waiting === undefined) return 'no-entry'
  // Settled meanwhile (another tab answered): nothing left to dismiss.
  if (!waiting) return 'dismissed'
  // Never `harness::ask::answer`: that delivers a dismissal message to the
  // agent. An older harness without `ask::dismiss` rejects, which the
  // notice reports, rather than messaging the agent.
  await client.call('harness::ask::dismiss', {
    session_id: sessionId,
    question_id: questionId,
    by: { channel: 'chat' },
  })
  return 'dismissed'
}

async function realSettleAsk(
  sessionId: string,
  questionId: string,
  outcome: 'answered' | 'dismissed',
  turnId?: string,
): Promise<void> {
  const client = await getIiiClient()
  await client.call('harness::ask::settle', {
    session_id: sessionId,
    question_id: questionId,
    outcome,
    ...(turnId ? { turn_id: turnId } : {}),
  })
}

/** Ask events for a session, with the same reconnect reseed as
 *  `realOnObserversChanged`. */
function realOnAskChanged(sessionId: string, onEvent: () => void): () => void {
  let disposed = false
  let off: (() => void) | null = null
  let offConn: (() => void) | null = null
  getIiiClient()
    .then((client) => {
      if (disposed) return
      off = startAskEventsSubscription(client, sessionId, onEvent)
      offConn = client.addConnectionStateListener((state) => {
        if (state === 'connected') onEvent()
      })
    })
    .catch(() => {})
  return () => {
    disposed = true
    off?.()
    offConn?.()
  }
}

async function realListObservers(
  sessionId: string,
): Promise<SessionObserverInfo[]> {
  const client = await getIiiClient()
  return listSessionObservers(client, sessionId)
}

async function realDisposeObserver(
  observerId: string,
  sessionId: string,
): Promise<void> {
  const client = await getIiiClient()
  await disposeSessionObserver(client, observerId, sessionId)
}

async function realResolveApproval(
  sessionId: string,
  functionCallId: string,
  decision: 'allow' | 'deny',
  opts?: {
    accessDuration?: 'once' | 'session' | 'always'
    namespace?: string
    pendingAt?: number
  },
): Promise<void> {
  const client = await getIiiClient()
  const reply = await client.call<{ resolved?: boolean }>('approval::resolve', {
    session_id: sessionId,
    function_call_id: functionCallId,
    decision,
    // Only ride `access_duration` on filesystem_access resolutions.
    ...(opts?.accessDuration ? { access_duration: opts.accessDuration } : {}),
    ...(opts?.namespace !== undefined ? { namespace: opts.namespace } : {}),
    ...(opts?.pendingAt !== undefined ? { pending_at: opts.pendingAt } : {}),
  })
  if (reply?.resolved === false) {
    throw new Error(
      'This request is no longer waiting, so your answer changed nothing.',
    )
  }
}

async function realAbortRun(sessionId: string): Promise<void> {
  const client = await getIiiClient()
  await stopTurn(client, sessionId)
}

/** Ask the actual assembly pipeline without permitting inference or mutation.
 * Fetch the complete persisted window, not the paginated rows loaded by chat.
 * Prompt/tool estimates remain a preview: the next user input and dynamic hooks
 * can change the next turn's size; this is not permission for future compactions.
 */
async function realPreviewModelSwitch(
  sessionId: string,
  model: ModelId,
  thinkingLevel?: string,
): Promise<{ needsCompaction: boolean; tokens: number; usable: number }> {
  const client = await getIiiClient()
  const status = await getTurnStatus(client, sessionId)
  if (status && isTurnActive(status.status)) {
    throw new Error(
      'Wait for the current turn to finish before switching models.',
    )
  }
  const { provider, model: id } = resolveRunParams(model)
  const policy = await client.call<{ allow_prune?: unknown }>(
    'harness::context-policy',
    { model: id },
  )
  if (!policy || typeof policy.allow_prune !== 'boolean') {
    throw new Error(
      'Could not determine the selected model’s context policy. Refresh the model list and try again.',
    )
  }
  const [items, prompt] = await Promise.all([
    fetchTranscript(sessionId, { includeImageData: true }),
    client.call<{ parts: Array<{ body: string }> }>(
      'harness::system-prompt::get',
      { session_id: sessionId },
    ),
  ])
  const anchor = latestCompactionAnchor(items)
  const window = compactionWindow(items, anchor)
  if (!window.length) return { needsCompaction: false, tokens: 0, usable: 0 }
  const categories = status?.context?.categories
  const knownThinkingLevels = ['minimal', 'low', 'medium', 'high', 'xhigh']
  const preview = await client.call<{
    token_count: number
    usable: number
    model_resolved: string
  }>('context::assemble', {
    messages: window.map((entry) => entry.message),
    model: { id, provider },
    system_prompt: prompt.parts.map((part) => part.body).join('\n\n'),
    options: {
      preview_only: true,
      // Older servers ignore preview_only: they must still never summarize.
      allow_compaction: false,
      allow_prune: policy.allow_prune,
      previous_summary: anchor?.summary ?? undefined,
      request_overhead_tokens:
        (categories?.tools ?? 0) + (categories?.overhead ?? 0),
      ...(thinkingLevel && knownThinkingLevels.includes(thinkingLevel)
        ? { thinking_level: thinkingLevel }
        : {}),
    },
  })
  if (
    preview.model_resolved === 'fallback' ||
    // The router has no such model now: it may be gone from the catalog.
    preview.model_resolved === 'remembered' ||
    !Number.isFinite(preview.token_count) ||
    !Number.isFinite(preview.usable)
  ) {
    throw new Error(
      'Could not resolve the selected model’s context budget. Refresh the model list and try again.',
    )
  }
  return {
    needsCompaction: preview.token_count > preview.usable,
    tokens: preview.token_count,
    usable: preview.usable,
  }
}

/** `harness::compact`'s outcome (harness `compaction::Outcome`). */
interface HarnessCompactOutcome {
  session_id: string
  compaction_id: string
  status: 'ok' | 'busy' | 'empty' | 'failed'
  /** The outcome as every client shows it. */
  message: string
  tokens_before?: number
  tokens_after?: number
  summary?: string
  /** Transcript rows it wrote, in order: start notice, then the outcome. */
  entry_ids: string[]
}

/**
 * Compaction that waits for its outcome — the model switch compacts before it
 * switches. The harness runs it (`harness::compact`): it reads the window the
 * next turn would assemble, lets the router resolve the summariser's limits,
 * persists the `compaction` record, refreshes the context snapshot and tells
 * every client watching the session (a "compacting…" notice, then the marker
 * or a notice saying why not, and `harness::on-compaction`). Nothing here
 * depends on this browser staying connected; `contextWindow` is unused — a
 * catalog window with a made-up output allowance oversized the summariser's
 * requests.
 */
async function realCompactSession(
  sessionId: string,
  model: ModelId,
  _contextWindow?: number,
  instructions?: string,
): Promise<CompactResult> {
  const { provider, model: modelId } = resolveRunParams(model)
  const guidance = instructions?.trim()
  try {
    const client = await getIiiClient()
    const outcome = await client.call<HarnessCompactOutcome>(
      'harness::compact',
      {
        session_id: sessionId,
        model: modelId,
        provider,
        ...(guidance ? { instructions: guidance } : {}),
      },
      // The summariser pipeline is budgeted up to ~300s server-side; the
      // SDK's default 30s invocation timeout would give up mid-summary.
      { timeoutMs: 330_000 },
    )
    switch (outcome?.status) {
      case 'ok':
        return {
          status: 'ok',
          tokensBefore: outcome.tokens_before ?? 0,
          autoContinued: false,
          summaryText: outcome.summary || '[prior conversation compacted]',
          compactionEntryId: outcome.entry_ids[outcome.entry_ids.length - 1],
          ownEntryIds: outcome.entry_ids,
        }
      case 'busy':
        return { status: 'busy' }
      case 'empty':
        return { status: 'empty' }
      case 'failed':
        return { status: 'error', message: outcome.message }
      default:
        return {
          status: 'error',
          message: `unexpected status: ${String(outcome?.status ?? 'null')}`,
        }
    }
  } catch (err) {
    return { status: 'error', message: errText(err) }
  }
}

async function realSwitchHarness(
  sessionId: string,
  harness: string,
): Promise<HarnessSwitchResult> {
  try {
    const client = await getIiiClient()
    const outcome = await client.call<{ from?: string; to?: string } | null>(
      'harness::switch',
      { session_id: sessionId, harness },
      // The switch waits for the session lock and gives release 15 s, past
      // the SDK's default 30 s invocation timeout.
      { timeoutMs: 60_000 },
    )
    return {
      status: 'switched',
      from: outcome?.from ?? '',
      to: outcome?.to ?? harness,
    }
  } catch (err) {
    const parsed = parseProjectError(err)
    return {
      status: 'refused',
      code: parsed?.code ?? null,
      message: parsed?.message ?? errText(err),
    }
  }
}

/**
 * `/compact` typed in the chat: sent through `harness::send` like any message,
 * which runs it as a server-side compaction instead of a turn. It resolves once
 * the harness accepted it; progress and outcome arrive as session events every
 * client sees. The harness keeps the command as a `command` row under this
 * message's `e_idem_` entry id, which the optimistic `/compact` row becomes
 * (the same row, live or re-read); the start notice and the outcome have ids
 * of their own. A `/compact` sent while another compaction runs writes no row:
 * its `busy` notice takes that id instead. A harness before 1.15 gave the id
 * to the start notice.
 */
async function realSendCompactCommand(
  sessionId: string,
  model: ModelId,
  text: string,
  messageId: string,
): Promise<void> {
  const { provider, model: modelId } = resolveRunParams(model)
  const client = await getIiiClient()
  await answerOf(
    messageId,
    client.call('harness::send', {
      session_id: sessionId,
      message: text,
      model: modelId,
      provider,
      idempotency_key: messageId,
    }),
  )
}

export const realBackend: ChatBackend = {
  id: 'real',
  stream: realStream,
  queueMessage: realQueueMessage,
  listQueued: realListQueued,
  connected: realConnected,
  hasMessage: realHasMessage,
  contextUsage: realContextUsage,
  checklist: realChecklist,
  removeQueued: realRemoveQueued,
  moveQueued: realMoveQueued,
  editQueued: realEditQueued,
  onQueuedMessage: realOnQueuedMessage,
  onTurnAutocompact,
  listObservers: realListObservers,
  onObserversChanged: realOnObserversChanged,
  listWaitingSessions: realListWaitingSessions,
  onAnyObserversChanged: realOnAnyObserversChanged,
  listNeedsYou: realListNeedsYou,
  onNeedsYouChanged: realOnNeedsYouChanged,
  askStates: realAskStates,
  onAskChanged: realOnAskChanged,
  dismissAsk: realDismissAsk,
  settleAsk: realSettleAsk,
  disposeObserver: realDisposeObserver,
  watchApprovals: realWatchApprovals,
  resolveApproval: realResolveApproval,
  abortRun: realAbortRun,
  compactSession: realCompactSession,
  sendCompactCommand: realSendCompactCommand,
  switchHarness: realSwitchHarness,
  previewModelSwitch: realPreviewModelSwitch,
}
