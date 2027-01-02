/**
 * Maps session-manager transcript entries to the console's UI message model
 * and reconciles live event snapshots into an ordered `Message[]`.
 *
 * Identity scheme (the reconciliation contract):
 * - A single-segment entry (user message, custom entry) renders as one UI
 *   message whose id IS the `entry_id`. The optimistic user message the
 *   console appends on send uses the predicted entry id
 *   (`e_idem_<message_id>`, derived from the `idempotency_key` the harness
 *   uses to seed the user entry), so the `message-added` snapshot replaces it
 *   in place.
 * - An assistant entry splits per content block into segments with ids
 *   `<entry_id>:<block_index>` (thinking → thought, text → assistant,
 *   function_call → function-call row). Each `message-updated` snapshot
 *   re-derives the segment list wholesale and replaces the entry's range.
 * - `function_result` entries render no row of their own; they fill the
 *   `output` of the function-call row with the matching `functionCallId`.
 * - An `elided` item (a paged read left the inside of a long function-call run
 *   out) produces the same rows with `unloaded: true` and no arguments or
 *   output; the whole entry from `session::messages-range` later replaces
 *   them in place through the same identity scheme, so the swap is invisible.
 * - Lifecycle custom entries (`error`, `recovery`, `reaction`) render durable
 *   system notices so failure state survives refresh.
 * - `custom_type: "compaction"` custom entries render the compaction marker.
 * - `custom_type: "model_notice"` (a harness or hook notice the harness
 *   persists and replays to the model) renders a quiet info notice with the
 *   text behind the collapsed details; harness bookkeeping
 *   (`message_order`, `runtime_context`) renders nothing.
 *
 * Events are at-least-once and unordered: callers keep the highest
 * `revision` per entry (see use-conversations) and treat `session::messages`
 * read-backs as the source of truth.
 */

import { SUPPORTED_IMAGE_MIME } from '@/lib/attachments/images'
import { readMarks } from '@/lib/attachments/marks'
import {
  compactionMarkerText,
  markedCompaction,
  parseCompactionFacts,
} from '@/lib/autocompact'
import { attachedFileLabel, parseAttachedFileHeader } from '@/lib/file-mentions'
import { parseMemoryNote } from '@/lib/memory-note'
import { isProvidersNote, parseMentionsNote } from '@/lib/mentions/notes'
import { observerNoticeHeadline } from '@/lib/observer-notice'
import { parseSkillUpdate } from '@/lib/skill-update'
import { parseSlashBlockHeader, slashChip } from '@/lib/slash-commands'
import type {
  Attachment,
  FunctionCallMessage,
  Message,
  MessagePatch,
  ObserverFiredData,
  SystemMessage,
  SystemNoticeFailure,
  SystemNoticeTechnicalDetails,
  ThoughtMessage,
  UserMessage,
} from '@/types/chat'
import {
  directCallEnvelope,
  heldCall,
  isAgentCall,
  isObserverFiredType,
  OBSERVER_FIRED_CUSTOM_TYPE,
  observerFiredOf,
  wrappedArguments,
} from './stored-records'
import type { AgentMessage, ContentBlock, TranscriptItem } from './types'

export const COMPACTION_CUSTOM_TYPE = 'compaction'
export { OBSERVER_FIRED_CUSTOM_TYPE }

/** The turn failure codes of Claude Code accounts (chat-projects §4.2, D147). */
const USAGE_LIMIT_CODE = 'llm.usage_limit'
const UNKNOWN_ACCOUNT_CODE = 'harness.unknown_account'

/**
 * A failure's account facts: `llm.usage_limit` with `details {usage_limit,
 * window?, resets_at_ms?, account}`, or `harness.unknown_account` naming the
 * removed account. The details are read from `details`, else
 * `error_details` (the router's name for them).
 */
function accountFailureFields(
  code: string | undefined,
  errorClass: string | undefined,
  d: Record<string, unknown>,
): Pick<SystemNoticeFailure, 'usageLimit' | 'unknownAccount'> {
  const raw =
    d.details && typeof d.details === 'object'
      ? (d.details as Record<string, unknown>)
      : d.error_details && typeof d.error_details === 'object'
        ? (d.error_details as Record<string, unknown>)
        : {}
  const account =
    typeof raw.account === 'string' && raw.account
      ? raw.account
      : typeof d.account === 'string' && d.account
        ? d.account
        : null
  if (code === UNKNOWN_ACCOUNT_CODE) {
    return account ? { unknownAccount: account } : {}
  }
  if (
    code !== USAGE_LIMIT_CODE &&
    errorClass !== USAGE_LIMIT_CODE &&
    raw.usage_limit !== true
  ) {
    return {}
  }
  return {
    usageLimit: {
      window:
        raw.window === 'five_hour' || raw.window === 'week' ? raw.window : null,
      resetsAtMs:
        typeof raw.resets_at_ms === 'number' &&
        Number.isFinite(raw.resets_at_ms)
          ? raw.resets_at_ms
          : null,
      account,
    },
  }
}

/**
 * The person's `/compact`, kept in the transcript (harness 1.15, chat-ux
 * W1.3): `{ text, name: "compact", instructions?, compaction_id,
 * timestamp }`, under the sender's `e_idem_<key>` id, the id of the
 * composer's optimistic row. The model never reads it.
 */
export const COMMAND_CUSTOM_TYPE = 'command'

/** Harness turn-failure record (`{ reason }`) — `finalize_failed`. */
export const ERROR_CUSTOM_TYPE = 'error'
/** Harness informational record (`{ reason, message }`) — e.g. max_turns. */
export const NOTICE_CUSTOM_TYPE = 'notice'
export const RECOVERY_CUSTOM_TYPE = 'recovery'
export const REACTION_CUSTOM_TYPE = 'reaction'
/** Harness or hook notice shown to the model (`{ text, kind? }`), replayed
 * to it on later steps. */
export const MODEL_NOTICE_CUSTOM_TYPE = 'model_notice'
/** Written by `harness::switch` (`{ from, to }`, harness ids). */
const HARNESS_SWITCH_CUSTOM_TYPE = 'harness_switch'
/** Harness bookkeeping records: never part of the chat. */
const HIDDEN_CUSTOM_TYPES = new Set(['message_order', 'runtime_context'])

/**
 * Calls the transcript never shows, nor their results (chat-projects
 * §1.2.3): the `harness::set-description` of older harnesses and of the chats
 * they wrote, whichever name the function exposure gave it (the function id, the native `__` wire name,
 * or an `agent_call` naming it).
 */
export const HIDDEN_FUNCTION_IDS: ReadonlySet<string> = new Set([
  'harness::set-description',
  'harness__set-description',
])

export function isHiddenFunctionId(functionId: string | undefined): boolean {
  return functionId !== undefined && HIDDEN_FUNCTION_IDS.has(functionId)
}

/**
 * Map one typed custom record (however it arrived — `item.custom` on events,
 * a `role: 'custom'` message on `session::messages` read-backs) to its UI
 * segments. `null` means "not a typed record" so the caller can fall back.
 */
function customSegments(
  entryId: string,
  customType: string,
  data: unknown,
  timestamp: number,
): Message[] | null {
  if (HIDDEN_CUSTOM_TYPES.has(customType)) return []
  if (isObserverFiredType(customType)) {
    return [observerFiredMessage(entryId, data, timestamp)]
  }
  switch (customType) {
    case MODEL_NOTICE_CUSTOM_TYPE:
      return modelNotice(entryId, data, timestamp)
    case COMPACTION_CUSTOM_TYPE:
      return [compactionMarker(entryId, data, timestamp)]
    case HARNESS_SWITCH_CUSTOM_TYPE:
      return harnessSwitchDivider(entryId, data, timestamp)
    case COMMAND_CUSTOM_TYPE:
      return commandRow(entryId, data, timestamp)
    // Harness failure/notice records: without these the turn can end in an
    // error the chat never shows (the session flips to "error" silently).
    case ERROR_CUSTOM_TYPE:
      return [
        lifecycleNotice(entryId, customType, data, timestamp) ??
          customNotice(entryId, data, 'error', 'turn failed', timestamp),
      ]
    case NOTICE_CUSTOM_TYPE:
      return [customNotice(entryId, data, 'info', 'notice', timestamp)]
    case RECOVERY_CUSTOM_TYPE:
    case REACTION_CUSTOM_TYPE: {
      const notice = lifecycleNotice(entryId, customType, data, timestamp)
      return notice ? [notice] : []
    }
    default:
      return null
  }
}

/** The person's command as the composer showed it when they sent it: the
 * same `command` user row, so the optimistic row and the harness's record
 * are one row, live or re-read. Its time is the record's, when it carries
 * one: a re-read would otherwise date it when it was read. */
function commandRow(
  entryId: string,
  data: unknown,
  timestamp: number,
): UserMessage[] {
  const d = (data ?? {}) as { text?: unknown; timestamp?: unknown }
  if (typeof d.text !== 'string' || !d.text.trim()) return []
  return [
    {
      id: entryId,
      role: 'user',
      content: d.text,
      createdAt:
        typeof d.timestamp === 'number' && Number.isFinite(d.timestamp)
          ? d.timestamp
          : timestamp,
      command: true,
    },
  ]
}

/** A reader's name for a note: the wrapper tag a hook put around it
 * (`<memory …>` → "memory"), else the harness's kind. */
function noteLabel(text: string, kind: unknown): string {
  const tag = text.trimStart().match(/^<([a-z][a-z0-9_-]*)[\s>]/i)?.[1]
  const raw = tag ?? (typeof kind === 'string' ? kind.trim() : '')
  return raw.replace(/[-_]+/g, ' ')
}

/** One quiet activity row ("Note to the model · <label>") with the note
 * behind its disclosure; the judge's mention notes read as the mentions. */
function modelNotice(
  entryId: string,
  data: unknown,
  timestamp: number,
): SystemMessage[] {
  const d = (data ?? {}) as { text?: unknown; kind?: unknown }
  if (typeof d.text !== 'string' || !d.text.trim()) return []
  // Under the console's broad policy any worker restart fires it: noise to
  // the person reading the chat. The model still gets the note.
  if (d.kind === 'registry-changed') return []
  // The list of mention names an agent may write: bookkeeping, every session.
  if (isProvidersNote(d.text)) return []
  const mentions = parseMentionsNote(d.text)
  const memory = mentions ? null : parseMemoryNote(d.text)
  const label = mentions ? 'mentions' : noteLabel(d.text, d.kind)
  return [
    {
      id: entryId,
      role: 'system',
      kind: 'model-note',
      tone: 'info',
      content: mentions
        ? 'Mentions resolved for the model'
        : label
          ? `Note to the model — ${label}`
          : 'Note to the model',
      note: {
        label,
        text: d.text,
        ...(mentions ? { mentions } : {}),
        ...(memory ? { memory } : {}),
      },
      createdAt: timestamp,
    },
  ]
}

function customNotice(
  entryId: string,
  data: unknown,
  tone: 'info' | 'error',
  fallback: string,
  timestamp: number,
): SystemMessage {
  const d = (data ?? {}) as {
    reason?: unknown
    message?: unknown
    tone?: unknown
  }
  const content =
    typeof d.message === 'string'
      ? d.message
      : typeof d.reason === 'string'
        ? tone === 'error'
          ? `turn failed — ${d.reason}`
          : d.reason
        : fallback
  return {
    id: entryId,
    role: 'system',
    kind: 'notice',
    content,
    // A record may raise its own tone (a compaction that failed warns).
    tone: d.tone === 'warn' || d.tone === 'error' ? d.tone : tone,
    createdAt: timestamp,
  }
}

/** The observer's display name: label, else state scope/key, else the observed function. */
export function observerFiredName(t: ObserverFiredData): string {
  if (t.label) return t.label
  if (t.key) return t.scope ? `${t.scope}/${t.key}` : t.key
  return t.function_id ?? 'observer'
}

/** The compact timeline copy: an explicit event action, then the observer's
 * display name for observers created without one. */
export function observerFiredEventText(t: ObserverFiredData): string {
  const action = t.action?.trim()
  return action || observerFiredName(t)
}

/**
 * Plain one-liner for the fired notice (also the a11y/fallback content).
 * Generic over the delivery target: an observer that notifies the session
 * reads "notified this chat", any function target reads "called <fn>". The legacy branch keeps historical
 * `'spawn'` records (written before spawn stopped being a binding target)
 * rendering as they did.
 */
export function observerFiredSummary(t: ObserverFiredData): string {
  const name = observerFiredEventText(t)
  const deliveredAction =
    t.target === 'spawn'
      ? `spawned${t.model ? ` ${t.model}` : ''}`
      : !t.target || t.target === 'notify' || t.target === 'harness::send'
        ? 'notified this chat'
        : `called ${t.target}`
  const lifecycle = observerLifecycleSummary(t)
  // Lifecycle-only records did not attempt their target. Keeping a call or
  // notification verb in their fallback summary would invent a delivery.
  if (
    t.outcome === 'expired' ||
    t.outcome === 'unregistered' ||
    t.outcome === 'invalidated'
  ) {
    return `${name} · ${lifecycle ?? 'observer retired'}`
  }
  const action =
    t.outcome === 'skipped'
      ? 'delivery skipped'
      : t.outcome === 'delivery_failed'
        ? !t.target || t.target === 'notify' || t.target === 'harness::send'
          ? 'notification failed'
          : `call to ${t.target} failed`
        : deliveredAction
  return `${name} · ${action}${lifecycle ? ` · ${lifecycle}` : ''}`
}

function observerLifecycleSummary(t: ObserverFiredData): string | null {
  switch (t.retirement_reason) {
    case 'once_consumed':
      return 'once consumed'
    case 'max_fires':
      return 'delivery limit reached'
    case 'expired':
      return 'observer expired'
    case 'unregistered':
      return 'observer manually removed'
    case 'invalidated':
      return 'observer invalidated'
    case 'exhausted':
      return 'observer exhausted'
  }
  if (!t.retired) return null
  // Historical successful one-shot records predate the structured reason;
  // "consumed" is accurate, while "removed" falsely implies a person.
  if (t.once && (!t.outcome || t.outcome === 'delivered'))
    return 'once consumed'
  return 'observer retired'
}

function observerFiredMessage(
  entryId: string,
  data: unknown,
  timestamp: number,
): SystemMessage {
  const t = observerFiredOf(data)
  return {
    id: entryId,
    role: 'system',
    kind: 'observer-fired',
    content: observerFiredSummary(t),
    tone: 'info',
    observer: t,
    createdAt: typeof t.fired_at === 'number' ? t.fired_at : timestamp,
  }
}

function lifecycleNotice(
  entryId: string,
  customType: string,
  data: unknown,
  timestamp: number,
): SystemMessage | null {
  const d = (data ?? {}) as Record<string, unknown>
  const status = typeof d.status === 'string' ? d.status : undefined
  const summary =
    typeof d.summary === 'string'
      ? d.summary
      : typeof d.reason === 'string'
        ? d.reason
        : undefined
  const createdAt = typeof d.timestamp === 'number' ? d.timestamp : timestamp

  if (customType === ERROR_CUSTOM_TYPE) {
    const code = typeof d.code === 'string' ? d.code : undefined
    const errorClass = typeof d.class === 'string' ? d.class : undefined
    const detail =
      typeof d.detail === 'string'
        ? d.detail
        : typeof d.reason === 'string'
          ? d.reason
          : typeof d.message === 'string'
            ? d.message
            : undefined
    const provider = typeof d.provider === 'string' ? d.provider : undefined
    const model = typeof d.model === 'string' ? d.model : undefined
    const technicalDetails: SystemNoticeTechnicalDetails = {
      code,
      class: errorClass,
      detail,
      provider,
      model,
    }
    const hasTechnicalDetails = Object.values(technicalDetails).some(Boolean)
    const nextActions = Array.isArray(d.next_actions)
      ? d.next_actions.filter(
          (action): action is string =>
            typeof action === 'string' && action.trim().length > 0,
        )
      : []
    const publicSummary =
      typeof d.summary === 'string'
        ? d.summary
        : 'The response could not be completed.'
    const partial = d.partial_result_available === true
    const recovery =
      d.recovery && typeof d.recovery === 'object'
        ? (d.recovery as Record<string, unknown>)
        : undefined
    const attempted =
      typeof recovery?.attempted === 'number' ? recovery.attempted : 0
    const maxAttempts =
      typeof recovery?.max_attempts === 'number'
        ? recovery.max_attempts
        : undefined
    const parts = [
      publicSummary,
      partial
        ? 'A partial response was preserved in this conversation and may be incomplete.'
        : undefined,
      attempted > 0
        ? `Automatic recovery stopped after ${attempted} of ${maxAttempts ?? attempted} attempts.`
        : undefined,
    ].filter((part): part is string => Boolean(part))
    const failure: SystemNoticeFailure = {
      summary: publicSummary,
      ...(typeof d.retryable === 'boolean' ? { retryable: d.retryable } : {}),
      ...(partial ? { partialResultAvailable: true } : {}),
      ...(attempted > 0
        ? {
            recoveryAttempted: attempted,
            ...(maxAttempts !== undefined
              ? { recoveryMaxAttempts: maxAttempts }
              : {}),
          }
        : {}),
      ...(typeof d.phase === 'string' ? { phase: d.phase } : {}),
      ...accountFailureFields(code, errorClass, d),
    }
    return {
      id: entryId,
      role: 'system',
      kind: 'turn-failure',
      content: parts.join(' '),
      tone: 'error',
      failure,
      ...(nextActions.length > 0 ? { nextActions } : {}),
      ...(hasTechnicalDetails ? { technicalDetails } : {}),
      createdAt,
    }
  }

  if (customType === RECOVERY_CUSTOM_TYPE) {
    return {
      id: entryId,
      role: 'system',
      kind: 'notice',
      content:
        summary ??
        (status === 'recovered'
          ? 'generation recovered after a transient interruption'
          : 'generation interrupted; attempting recovery'),
      tone: status === 'recovered' ? 'info' : 'warn',
      createdAt,
    }
  }

  if (customType === REACTION_CUSTOM_TYPE) {
    const label =
      status === 'spawned'
        ? 'reaction spawned'
        : status === 'called'
          ? 'reaction called'
          : status === 'waiting'
            ? 'reaction waiting'
            : status === 'blocked'
              ? 'reaction blocked'
              : 'reaction failed'
    return {
      id: entryId,
      role: 'system',
      kind: 'notice',
      content: summary ? `${label} — ${summary}` : label,
      tone:
        status === 'blocked' || status === 'failed'
          ? 'error'
          : status === 'waiting'
            ? 'warn'
            : 'info',
      createdAt,
    }
  }

  return null
}

/** The harness wraps every function call in agent_call; unwrap for display. */
function unwrapFunctionCall(
  block: Extract<ContentBlock, { type: 'function_call' }>,
): {
  functionId: string
  input: unknown
  description?: string
  unresolvedTarget?: boolean
  calledNamespace?: string
  writtenInput?: unknown
} {
  if (isAgentCall(block.function_id)) {
    if (block.arguments && typeof block.arguments === 'object') {
      const args = block.arguments as {
        function?: unknown
        description?: unknown
        payload?: unknown
        namespace?: unknown
        _streaming?: unknown
      }
      // Mid-stream, the harness supplies both incrementally reconstructed
      // fields and a bounded raw tail. Preserve the structured payload for
      // the request pane while `_streaming` keeps its live-state treatment.
      const streaming =
        typeof args._streaming === 'string' ? args._streaming : undefined
      const description =
        typeof args.description === 'string' &&
        args.description.trim().length > 0
          ? args.description.trim()
          : undefined
      const calledNamespace =
        typeof args.namespace === 'string' && args.namespace.trim()
          ? { calledNamespace: args.namespace.trim() }
          : {}
      if (typeof args.function === 'string' && args.function.length > 0) {
        if (streaming !== undefined) {
          const input =
            args.payload &&
            typeof args.payload === 'object' &&
            !Array.isArray(args.payload)
              ? {
                  ...(args.payload as Record<string, unknown>),
                  _streaming: streaming,
                }
              : { _streaming: streaming }
          return {
            functionId: args.function,
            input,
            description,
            ...calledNamespace,
          }
        }
        return {
          functionId: args.function,
          input: wrappedArguments(args),
          description,
          ...calledNamespace,
        }
      }
      if (streaming !== undefined) {
        return {
          functionId: block.function_id,
          input: { _streaming: streaming },
          description,
          unresolvedTarget: true,
        }
      }
    }
    // Before the incremental parser has observed a non-empty target (or for
    // malformed provider output), render a placeholder instead of the literal
    // `agent_call`; the next snapshot self-corrects as soon as a value is
    // available.
    return {
      functionId: block.function_id,
      input: block.arguments,
      unresolvedTarget: true,
    }
  }
  // A direct call with the wrapper's arguments, recorded before the harness
  // recorded it as the `agent_call` it ran as.
  const envelope = directCallEnvelope(block.function_id, block.arguments)
  // In `agent_call` exposure the harness reads these as the wrapper's
  // (`plan_call`), in native exposure as the function's own. The transcript
  // doesn't say which, so the row keeps all of them.
  const args = block.arguments as Record<string, unknown> | null
  const twoWays =
    args?._streaming === undefined &&
    (typeof args?.function === 'string' || args?.payload !== undefined)
  return {
    functionId: block.function_id,
    input: envelope ? envelope.payload : args,
    ...(envelope?.description ? { description: envelope.description } : {}),
    ...(twoWays ? { writtenInput: args } : {}),
  }
}

function textOf(blocks: ContentBlock[]): string {
  let out = ''
  for (const block of blocks) {
    if (block.type === 'text') out += block.text
  }
  return out
}

/** The picture types drawn from their bytes: PNG, JPEG, GIF and WebP. */
export function isDrawableImage(mime: string): boolean {
  return SUPPORTED_IMAGE_MIME.has(mime.toLowerCase())
}

/**
 * An `image` block as the attachment it is drawn from, the `index`-th picture
 * of its message. The bytes, when present, are what it is drawn from: an old
 * worker that ignored `include_image_data` lands here and renders as it
 * always did. The id rides along either way: it pairs a user's picture with
 * its `file` reference, and when the bytes were left out it is all the
 * picture has to fetch them by. A `data:` url is built only for a type every
 * browser draws as a plain picture (PNG, JPEG, GIF, WebP): never for an SVG,
 * whatever the block claims.
 */
export function imageBlockAttachment(
  block: { mime?: string; data?: string; attachment_id?: string },
  index: number,
): Attachment {
  const mime = block.mime || 'image/png'
  const attachmentId = block.attachment_id || undefined
  return {
    id: attachmentId ?? `image-${index}`,
    name: `image ${index}`,
    // Base64 inflates by a third; the original byte count is what a person
    // recognises, so report that rather than the encoded length.
    size: Math.floor((block.data?.length ?? 0) * 0.75),
    type: mime,
    dataUrl:
      block.data && isDrawableImage(mime)
        ? `data:${mime};base64,${block.data}`
        : undefined,
    ...(attachmentId ? { attachmentId } : {}),
  }
}

/**
 * Whether nothing says that the reference at `at` was put there: no text comes
 * after it, and not its own picture right behind it. An older message with a
 * single picture looks like one that ends in it, and is shown that way.
 */
function isTrailing(blocks: ContentBlock[], at: number): boolean {
  const [block, next] = [blocks[at], blocks[at + 1]]
  const pair =
    block.type === 'file' &&
    next?.type === 'image' &&
    next.attachment_id === block.attachment_id
  return !pair && !blocks.slice(at + 1).some(({ type }) => type === 'text')
}

/**
 * Split a user message's blocks into visible text and attachment chips.
 * `<attached-file …>` blocks are console-authored `#file(...)` mention and
 * document expansions — rendering their full content in the user bubble would
 * dump whole files into the chat, so they collapse to chips instead (failure
 * placeholders keep the error visible in the chip name). `<skill>` blocks
 * are slash expansions and collapse the same way — the typed command stays
 * the visible text, the body becomes a chip.
 *
 * An image block is the picture itself, sent to a vision model. It becomes a
 * chip carrying its own thumbnail: without this a conversation reloaded from
 * history shows the question and no sign that a screenshot went with it.
 * When the read left the bytes out (`data: ""`, `attachment_id` set) the
 * chip carries the id instead and the thumbnail is fetched when the chip
 * scrolls into view; a chip with neither `dataUrl` nor `file` but an
 * `attachmentId` is what tells the renderer the bytes live in the store.
 *
 * A `file` block is a reference to the original bytes session-manager kept.
 * The console sends it ALONGSIDE the expansion of the same file, so a message
 * would otherwise grow two chips per attachment; `mergeFileChips` folds each
 * pair into the one chip that can hand the original back out. Where a
 * reference sits among the text blocks is where its chip sat in the words,
 * unless the words say it themselves (`readMarks`).
 */
function splitUserContent(blocks: ContentBlock[]): {
  text: string
  attachments: Attachment[]
} {
  let text = ''
  const slots: ChipSlot[] = []
  let imageIndex = 0
  // Pictures that could not be stored stand in the words themselves.
  const alone: Array<{ slot: ChipSlot; offset: number }> = []
  for (const [at, block] of blocks.entries()) {
    if (block.type === 'image') {
      imageIndex += 1
      const slot: ChipSlot = {
        kind: 'image',
        chip: imageBlockAttachment(block, imageIndex),
      }
      slots.push(slot)
      if (!block.attachment_id) alone.push({ slot, offset: text.length })
      continue
    }
    if (block.type === 'file') {
      slots.push({
        kind: 'file',
        mime: block.mime,
        chip: {
          id: block.attachment_id,
          name: block.name,
          size: block.size,
          type: block.mime,
          attachmentId: block.attachment_id,
          // The send lays a reference among the text blocks where its chip
          // sat (`placement.ts`), so the words read so far are its place.
          // One after all the words (every reference, on a message sent
          // before that) reads as the end.
          offset: text.length,
          ...(isTrailing(blocks, at) ? { trailing: true as const } : {}),
        },
      })
      continue
    }
    if (block.type !== 'text') continue
    const header = parseAttachedFileHeader(block.text)
    if (header) {
      const label = attachedFileLabel(header)
      slots.push({
        kind: 'mention',
        path: header.path,
        chip: {
          id: `mention-${label}`,
          name: header.error ? `${label} (${header.error})` : label,
          size: header.size ?? 0,
          type: 'text/x-file-mention',
        },
      })
      continue
    }
    const slash = parseSlashBlockHeader(block.text)
    if (slash) {
      slots.push({ kind: 'slash', chip: slashChip(slash, block.text.length) })
    } else {
      text += block.text
    }
  }
  for (const { slot, offset } of alone) {
    // After all the words says nothing: every picture used to be there.
    if (offset < text.length) slot.chip = { ...slot.chip, offset }
  }
  return readMarks(text, mergeFileChips(slots))
}

/** One chip and where it came from, so a `file` reference can find its twin. */
type ChipSlot =
  | { kind: 'image'; chip: Attachment }
  | { kind: 'mention'; path: string; chip: Attachment }
  | { kind: 'file'; mime: string; chip: Attachment }
  | { kind: 'slash'; chip: Attachment }

/**
 * One chip per attachment, however many blocks it became on the wire.
 *
 * A document goes out as an `<attached-file path="…">` expansion plus a
 * `file` reference to the same name; a picture as an image block plus a
 * `file` reference with an image type. The reference is the chip that
 * survives — it is the one that carries the real name, the real size and the
 * id the bytes live under — but it takes what only its twin knows: the
 * mention's label when that says more than the name (a line range, the
 * reason a read failed), the image's thumbnail.
 *
 * Image blocks carry no name. One that names its stored original pairs with
 * the reference of the same id; the rest pair by order alone. That holds
 * because the send path writes both lists in attachment order, and a picture
 * that never became an image block (refused for a model without vision, or
 * too large) went out as a named failure expansion instead, which the name
 * match above claims first. An image whose bytes were left out of the read
 * brings nothing but its id to the merge: the reference already carries it,
 * and the missing thumbnail is what marks the chip as one to fetch later.
 */
function mergeFileChips(slots: ChipSlot[]): Attachment[] {
  const files = slots.filter((s) => s.kind === 'file')
  if (files.length === 0) return slots.map((s) => s.chip)

  const absorbed = new Set<ChipSlot>()
  const unpairedImages = slots.filter((s) => s.kind === 'image')
  for (const file of files) {
    const mention = slots.find(
      (s): s is Extract<ChipSlot, { kind: 'mention' }> =>
        s.kind === 'mention' && !absorbed.has(s) && s.path === file.chip.name,
    )
    if (mention) {
      absorbed.add(mention)
      if (mention.chip.name !== file.chip.name) {
        file.chip = { ...file.chip, name: mention.chip.name }
      }
      continue
    }
    if (!file.mime.startsWith('image/')) continue
    const byId = unpairedImages.findIndex(
      (s) => s.chip.attachmentId === file.chip.attachmentId,
    )
    const image =
      byId >= 0 ? unpairedImages.splice(byId, 1)[0] : unpairedImages.shift()
    if (!image) continue
    absorbed.add(image)
    if (image.chip.dataUrl) {
      file.chip = { ...file.chip, dataUrl: image.chip.dataUrl }
    }
  }
  return slots.filter((s) => !absorbed.has(s)).map((s) => s.chip)
}

/**
 * `harness::spawn` appends the firing event (or a join's gathered inputs) to
 * the task as a trailing `<event>`/`<inputs>` fenced-JSON block. Split it off
 * so the task renders as clean prose and the payload as collapsible JSON.
 * Tolerant of whitespace collapse; pretty-prints when the JSON parses.
 */
const REACTION_APPENDIX =
  /\n*<(event|inputs)>\s*(?:```json\n?)?([\s\S]*?)(?:\n?```)?\s*<\/\1>\s*$/

export function splitReactionTask(content: string): {
  task: string
  appendix?: { label: 'event' | 'inputs'; json: string }
} {
  const m = content.match(REACTION_APPENDIX)
  if (!m || m.index === undefined) return { task: content }
  let json = m[2].trim()
  try {
    json = JSON.stringify(JSON.parse(json), null, 2)
  } catch {
    // Not valid JSON (truncated event?) — show it raw rather than hide it.
  }
  return {
    task: content.slice(0, m.index).trimEnd(),
    appendix: { label: m[1] as 'event' | 'inputs', json },
  }
}

function compactionMarker(
  entryId: string,
  data: unknown,
  timestamp: number,
): SystemMessage {
  const d = (data ?? {}) as {
    summary?: unknown
    tokens_before?: unknown
    timestamp?: unknown
  }
  const tokensBefore = typeof d.tokens_before === 'number' ? d.tokens_before : 0
  // Phase 3 (contract C): the record says what fired it, at what size, by
  // which rule, and the whole context before and after. `/compact` and an
  // older record (no `trigger`) read as before (§3.3.5).
  const facts = markedCompaction(parseCompactionFacts(data))
  return {
    id: entryId,
    role: 'system',
    kind: 'compaction',
    content: facts
      ? compactionMarkerText(facts)
      : tokensBefore > 0
        ? `compacted ${tokensBefore.toLocaleString()} tokens`
        : 'conversation compacted',
    tone: 'info',
    summaryText: typeof d.summary === 'string' ? d.summary : undefined,
    tokensBefore,
    ...(facts ? { compaction: facts } : {}),
    createdAt: typeof d.timestamp === 'number' ? d.timestamp : timestamp,
  }
}

/** The divider a harness switch leaves in the chat. The ids in `content`
 * serve export and any reader without the catalogue. */
function harnessSwitchDivider(
  entryId: string,
  data: unknown,
  timestamp: number,
): Message[] {
  const { from, to } = (data ?? {}) as { from?: unknown; to?: unknown }
  if (typeof from !== 'string' || !from || typeof to !== 'string' || !to) {
    return []
  }
  return [
    {
      id: entryId,
      role: 'system',
      kind: 'harness-switch',
      tone: 'info',
      content: `Switched from ${from} to ${to}`,
      harnessSwitch: { from, to },
      createdAt: timestamp,
    },
  ]
}

/**
 * Derive the UI segments for one transcript item. `function_result` entries
 * return [] — they pair into an existing function-call row instead (see
 * applyEntryUpsert).
 */
export function entrySegments(
  item: TranscriptItem,
  sessionId?: string,
): Message[] {
  if (item.custom) {
    return (
      customSegments(
        item.entry_id,
        item.custom.custom_type,
        item.custom.data,
        Date.now(),
      ) ?? []
    )
  }
  const message = item.message
  if (!message) return []

  switch (message.role) {
    case 'user': {
      // Internal recovery prompt sent back to the model. The paired durable
      // `recovery` custom entry explains the attempt to the user without
      // making this machine-authored instruction look human-authored.
      if (item.entry_id.includes('_transient_resume_')) return []
      const origin = item.origin as
        | {
            notification?: unknown
            binding?: unknown
            reaction?: unknown
            spawn?: unknown
            validation?: unknown
            skill_update?: unknown
          }
        | undefined
      const { text, attachments } = splitUserContent(message.content)
      if (
        origin?.skill_update === true ||
        /^e_.+_skills_\d+$/.test(item.entry_id)
      ) {
        // The harness re-sent the model its skill index. The model needs the
        // whole block; the reader gets a one-line marker with the list behind
        // a disclosure. An unrecognised shape stays a plain notice.
        const skills = parseSkillUpdate(text)
        return [
          skills
            ? {
                id: item.entry_id,
                role: 'system',
                kind: 'skills',
                tone: skills.available ? 'info' : 'warn',
                content: text,
                skills,
                createdAt: message.timestamp,
              }
            : {
                id: item.entry_id,
                role: 'system',
                kind: 'notice',
                tone: 'info',
                content: text,
                createdAt: message.timestamp,
              },
        ]
      }
      const isNotif =
        origin?.notification === true || isNotificationEntryId(item.entry_id)
      const observerId = isNotif
        ? notificationBindingId(item.entry_id, origin?.binding)
        : undefined
      // A react-fired task delivered into this session (origin on events;
      // persisted reads carry no origin, so recognize both entry formats).
      const isReaction =
        origin?.reaction === true ||
        item.entry_id.startsWith('e_spawned_') ||
        item.entry_id.startsWith('e_react_')
      // A direct `harness::spawn` seed task — same pattern, `e_spawn_` prefix.
      const isSpawn =
        origin?.spawn === true || item.entry_id.startsWith('e_spawn_')
      // A validation nudge — the harness re-prompting after the output
      // contract or a post-turn validator rejected the result. Persisted
      // entries are `e_<turn_id>_nudge_<attempt>`.
      const isValidation =
        origin?.validation === true || /_nudge_\d+$/.test(item.entry_id)
      const split = isReaction ? splitReactionTask(text) : { task: text }
      const msg: UserMessage = {
        id: item.entry_id,
        role: 'user',
        content: split.task,
        createdAt: message.timestamp,
        ...(attachments.length > 0 ? { attachments } : {}),
        ...(isNotif ? { notification: true } : {}),
        ...(observerId ? { observerId } : {}),
        ...(isReaction ? { reaction: true } : {}),
        ...(isSpawn ? { spawn: true } : {}),
        ...(isValidation ? { validation: true } : {}),
        ...(split.appendix ? { reactionEvent: split.appendix } : {}),
      }
      return [msg]
    }
    case 'assistant': {
      const segments = assistantSegments(
        item.entry_id,
        message,
        sessionId,
        item.elided === true,
      )
      // Hook annotations from the entry origin: which memory bank and
      // memories fed this generate. Tag the first assistant segment so
      // the chat renders one memory chip per reply.
      const md = item.origin as
        | {
            memory_bank?: unknown
            memory_recalled?: unknown
            memory_ids?: unknown
            memory_banks?: unknown
            memory_rules?: unknown
            memory_rules_truncated?: unknown
            memory_retrieval?: unknown
          }
        | undefined
      if (typeof md?.memory_bank === 'string') {
        const first = segments.find((s) => s.role === 'assistant')
        if (first && first.role === 'assistant') {
          first.memory = {
            bank: md.memory_bank,
            memories:
              typeof md.memory_recalled === 'number' ? md.memory_recalled : 0,
            memoryIds: Array.isArray(md.memory_ids)
              ? md.memory_ids.filter((v): v is string => typeof v === 'string')
              : [],
            memoryBanks: Array.isArray(md.memory_banks)
              ? md.memory_banks.filter(
                  (v): v is string => typeof v === 'string',
                )
              : [],
            ...(typeof md.memory_rules === 'number'
              ? { rules: md.memory_rules }
              : {}),
            ...(md.memory_rules_truncated === true ? { truncated: true } : {}),
            ...(md.memory_retrieval === 'bm25-entity-semantic'
              ? { semantic: true }
              : {}),
          }
        }
      }
      return segments
    }
    case 'function_result':
      return []
    case 'custom': {
      // `session::messages` read-backs surface kind:custom entries as a
      // `role: 'custom'` message (`custom_type` + `details`) — the same
      // records some paths deliver as `item.custom`. Dispatch typed records
      // through the shared mapper first; anything unrecognized falls back to
      // its display text.
      const typed = customSegments(
        item.entry_id,
        message.custom_type,
        message.details,
        message.timestamp,
      )
      if (typed) return typed
      const content = message.display ?? textOf(message.content)
      if (!content) return []
      const msg: SystemMessage = {
        id: item.entry_id,
        role: 'system',
        kind: 'notice',
        content,
        tone: 'info',
        createdAt: message.timestamp,
      }
      return [msg]
    }
  }
}

/**
 * Recover the binding identity from the trusted origin first, then from the
 * deterministic ids used by current and historical Harness versions.
 */
export function notificationBindingId(
  entryId: string,
  originBinding?: unknown,
): string | undefined {
  if (typeof originBinding === 'string' && originBinding) return originBinding

  const ordinalFire = /^e_fire_(.+)_\d+$/.exec(entryId)
  if (ordinalFire?.[1]) return ordinalFire[1]

  for (const prefix of [
    'e_expire_',
    'e_stalespawn_',
    'e_claimfail_',
    'e_condfail_',
    'e_notify_',
  ]) {
    if (entryId.startsWith(prefix)) {
      const id = entryId.slice(prefix.length)
      return id || undefined
    }
  }
  return undefined
}

/** The deterministic entry id of a Harness-injected notification. */
export function isNotificationEntryId(entryId: string): boolean {
  return /^(?:e_notify_|e_fire_|e_expire_|e_stalespawn_|e_claimfail_|e_condfail_)/.test(
    entryId,
  )
}

/**
 * A server-queued row's text in the queued strip. A queued notification shows
 * `Notification · <label>` (the text between `[notification] ` and the first
 * `: `), not its raw event JSON — or, for an observer notice, its headline
 * (`observerNoticeHeadline`); any other row keeps its text.
 */
export function queuedRowText(row: {
  id: string
  text: string
  origin?: unknown
}): string {
  const notification =
    (row.origin as { notification?: unknown } | undefined)?.notification ===
      true || isNotificationEntryId(row.id)
  if (!notification) return row.text || '(notification)'
  // An observer notice the harness wrote for the agent reads in iii's words.
  const headline = observerNoticeHeadline(row.text)
  if (headline) return `Notification · ${headline}`
  const body = row.text.replace(/^\[notification\]\s*/, '')
  const cut = body.indexOf(': ')
  // An unlabeled event starts with its JSON; a colon inside it is no label.
  return cut > 0 && !/^[{["]/.test(body)
    ? `Notification · ${body.slice(0, cut)}`
    : 'Notification'
}

/**
 * The label an elided call keeps. `session::messages-tail` drops every call's
 * arguments except an `agent_call` wrapper's string `function` and
 * `description`, so the placeholder row reads the same before and after the
 * whole entry is fetched.
 */
function elidedCallLabel(
  block: Extract<ContentBlock, { type: 'function_call' }>,
): { functionId: string; description?: string; unresolvedTarget: boolean } {
  if (!isAgentCall(block.function_id)) {
    return { functionId: block.function_id, unresolvedTarget: false }
  }
  const args =
    block.arguments && typeof block.arguments === 'object'
      ? (block.arguments as { function?: unknown; description?: unknown })
      : {}
  const description =
    typeof args.description === 'string' && args.description.trim().length > 0
      ? args.description.trim()
      : undefined
  return typeof args.function === 'string' && args.function.length > 0
    ? { functionId: args.function, description, unresolvedTarget: false }
    : { functionId: block.function_id, description, unresolvedTarget: true }
}

function assistantSegments(
  entryId: string,
  message: Extract<AgentMessage, { role: 'assistant' }>,
  sessionId?: string,
  elided = false,
): Message[] {
  const out: Message[] = []
  let pictures = 0
  for (const [i, block] of message.content.entries()) {
    const id = `${entryId}:${i}`
    // A placeholder call: the page kept the block's id and function id and
    // dropped the arguments — except an `agent_call` wrapper's label
    // (`function` + `description`), which the row shows exactly as a whole
    // entry would. A wrapper whose target did not survive keeps the wrapper
    // name until its (elided) result names the real function.
    if (
      block.type === 'function_call' &&
      (isHiddenFunctionId(block.function_id) ||
        isHiddenFunctionId(elidedCallLabel(block).functionId))
    ) {
      continue
    }
    if (block.type === 'function_call' && elided) {
      const { functionId, description, unresolvedTarget } =
        elidedCallLabel(block)
      const msg: FunctionCallMessage = {
        id,
        role: 'function-call',
        functionId,
        ...(description ? { description } : {}),
        input: undefined,
        unloaded: true,
        ...(unresolvedTarget ? { unresolvedTarget: true } : {}),
        functionCallId: block.id,
        sessionId,
        createdAt: message.timestamp,
      }
      out.push(msg)
      continue
    }
    switch (block.type) {
      case 'thinking':
        if (block.text.length === 0) break
        out.push({
          id,
          role: 'thought',
          content: block.text,
          durationMs: 0,
          createdAt: message.timestamp,
        })
        break
      case 'text':
        if (block.text.length === 0) break
        out.push({
          id,
          role: 'assistant',
          content: block.text,
          agent: message.agent,
          model: message.model,
          ...(message.provider ? { provider: message.provider } : {}),
          stopReason: message.stop_reason,
          createdAt: message.timestamp,
        })
        break
      case 'function_call': {
        const {
          functionId,
          input,
          description,
          unresolvedTarget,
          calledNamespace,
          writtenInput,
        } = unwrapFunctionCall(block)
        const msg: FunctionCallMessage = {
          id,
          role: 'function-call',
          functionId,
          description,
          input,
          unresolvedTarget,
          ...(calledNamespace ? { calledNamespace } : {}),
          writtenInput,
          functionCallId: block.id,
          sessionId,
          createdAt: message.timestamp,
        }
        out.push(msg)
        break
      }
      case 'image': {
        // A picture of the reply (an ACP agent's): it follows the prose it
        // came after, in that segment, so text, picture, text reads in order
        // (the text after it is a segment of its own). One that opens the
        // message, or follows a call or a thought, is a segment of its own.
        pictures += 1
        const picture = imageBlockAttachment(block, pictures)
        const last = out[out.length - 1]
        if (last?.role === 'assistant') {
          last.pictures = [...(last.pictures ?? []), picture]
          break
        }
        out.push({
          id,
          role: 'assistant',
          content: '',
          pictures: [picture],
          agent: message.agent,
          model: message.model,
          ...(message.provider ? { provider: message.provider } : {}),
          stopReason: message.stop_reason,
          createdAt: message.timestamp,
        })
        break
      }
      case 'function_result':
        break
    }
  }
  return out
}

/** Non-error output mirrors `function_execution_end.result`. */
export function functionResultOutput(
  message: Extract<AgentMessage, { role: 'function_result' }>,
): unknown {
  if (message.is_error) {
    return {
      error: {
        kind: 'function_error',
        message:
          textOf(message.content).replace(/\s+/g, ' ').trim() ||
          'function returned an error',
        details: message.details,
        content: message.content,
      },
    }
  }
  return { content: message.content, details: message.details }
}

/** Whether a UI message id is one of `entryId`'s segments (see the header). */
export function belongsToEntry(messageId: string, entryId: string): boolean {
  return messageId === entryId || messageId.startsWith(`${entryId}:`)
}

/** The transcript entry a UI message id was derived from. */
export function entryIdOfMessage(messageId: string): string {
  const colon = messageId.indexOf(':')
  return colon === -1 ? messageId : messageId.slice(0, colon)
}

/** Patchable transient state for a function-call row. */
export type FcallPatch = Partial<
  Pick<
    FunctionCallMessage,
    | 'running'
    | 'pendingApproval'
    | 'output'
    | 'durationMs'
    | 'sessionId'
    | 'functionCallId'
    | 'namespace'
    | 'filesystemAccess'
    | 'functionId'
    | 'unresolvedTarget'
    | 'unloaded'
    | 'failed'
    | 'brief'
    | 'resultEntryId'
    | 'resultRevision'
  >
>

/**
 * A call whose result is on record. Approval events are delivered
 * at-least-once with no order against the transcript's own events, so a
 * pending or "released, now running" notice can land after the result
 * did; a settled row must never be reopened or set spinning by one.
 */
export function isCallSettled(row: FunctionCallMessage): boolean {
  return row.output !== undefined || row.resultEntryId !== undefined
}

/**
 * A call id is unique within a turn only: some models use the same ones again
 * in the next. So an id is looked up among the rows of one session, and a row
 * made by another transcript entry (`<entry>:<block>`) is another call.
 */
function rowsOfCallId(
  messages: Message[],
  functionCallId: string,
  sessionId: string | undefined,
): FunctionCallMessage[] {
  return messages.filter(
    (m): m is FunctionCallMessage =>
      m.role === 'function-call' &&
      m.functionCallId === functionCallId &&
      (!sessionId || !m.sessionId || m.sessionId === sessionId),
  )
}

export const isEntryRow = (m: Message) => m.id.includes(':')

/** Finished, and somebody wrote since: a call of an earlier turn. */
const isFromBefore = (messages: Message[], row: FunctionCallMessage) =>
  isCallSettled(row) &&
  messages.slice(messages.indexOf(row)).some((m) => m.role === 'user')

/**
 * The rows a result belongs to: the one that has it already, or the last call
 * with its id and what the page made for that call. A call of an earlier turn
 * is not it, nor one that has another result: a call never gets a second one.
 * Then the result came ahead of its own call.
 */
function rowsOfResult(
  messages: Message[],
  functionCallId: string,
  resultEntryId: string,
  sessionId: string | undefined,
): Set<Message> {
  const rows = rowsOfCallId(messages, functionCallId, sessionId)
  const known = rows.filter((row) => row.resultEntryId === resultEntryId)
  if (known.length > 0) return new Set(known)
  const last = rows.filter(isEntryRow).at(-1)
  const own = rows.filter((row) => !isEntryRow(row) && !isCallSettled(row))
  if (!last || last.resultEntryId !== undefined || isFromBefore(messages, last))
    return new Set(own)
  return new Set([last, ...own])
}

/**
 * Patch the function-call row matching `functionCallId`. Returns the same
 * array when no row matched (caller may then append a fallback row).
 */
export function applyFcallPatch(
  messages: Message[],
  functionCallId: string,
  patch: FcallPatch | ((row: FunctionCallMessage) => FcallPatch),
  only: ReadonlySet<Message> | null = null,
): { messages: Message[]; found: boolean } {
  let found = false
  const next = messages.map((m) => {
    if (m.role !== 'function-call' || m.functionCallId !== functionCallId)
      return m
    if (only && !only.has(m)) return m
    found = true
    return {
      ...m,
      ...(typeof patch === 'function' ? patch(m) : patch),
    } as Message
  })
  return { messages: found ? next : messages, found }
}

/**
 * The row of a call from its entry (`segment`), with what this window already
 * knows of the call (`existing`): its result, an approval it waits for.
 */
export function carryLiveCall(
  segment: FunctionCallMessage,
  existing: FunctionCallMessage,
): FunctionCallMessage {
  // A re-read page elides a call this window already holds whole (a
  // reconnect re-hydrates the tail), or whole but for its long result.
  // Nothing on the page is newer than the row: keep it, under the page's
  // segment id.
  if (
    segment.unloaded &&
    (!existing.unloaded || existing.input !== undefined)
  ) {
    return {
      ...existing,
      id: segment.id,
      createdAt: segment.createdAt,
      // A row made from an approval lacks what the agent said the call is for.
      description: existing.description ?? segment.description,
    }
  }
  // A whole entry replacing a placeholder brings the arguments, but the
  // result is its own entry. If that result is known and still unfetched,
  // the row stays a placeholder until it lands; a placeholder with no
  // result on record has none coming (an interrupted call) and settles.
  const stillUnloaded =
    segment.unloaded === true ||
    (existing.unloaded === true &&
      existing.resultEntryId !== undefined &&
      existing.output === undefined)
  return {
    ...segment,
    output: existing.output,
    durationMs: existing.durationMs,
    running: existing.running,
    pendingApproval: existing.pendingApproval,
    sessionId: existing.sessionId ?? segment.sessionId,
    namespace: existing.namespace ?? segment.namespace,
    calledNamespace: existing.calledNamespace ?? segment.calledNamespace,
    filesystemAccess: existing.filesystemAccess ?? segment.filesystemAccess,
    pendingAt: existing.pendingAt,
    resultEntryId: existing.resultEntryId ?? segment.resultEntryId,
    ...(stillUnloaded ? { unloaded: true } : {}),
    ...(existing.failed ? { failed: true } : {}),
    ...(existing.brief ? { brief: existing.brief } : {}),
    ...(existing.resultRevision !== undefined
      ? { resultRevision: existing.resultRevision }
      : {}),
    // A re-read placeholder keeps the label its result already resolved
    // when the page itself only knows the wrapper name.
    ...(segment.unloaded && !isAgentCall(existing.functionId)
      ? { functionId: existing.functionId, unresolvedTarget: false }
      : {}),
    // The gate holds the call that will run: its record stands while the call
    // waits, whatever a revision of the entry says.
    ...(existing.pendingApproval ? heldCall(existing, segment) : {}),
    description: segment.description ?? existing.description,
  }
}

/**
 * Patch the message with this id. A patch that is a function gets the message
 * as it stands: the one last drawn can be a revision behind.
 */
export function applyMessagePatch(
  messages: Message[],
  messageId: string,
  patch: MessagePatch | ((message: Message) => MessagePatch),
): Message[] {
  return messages.map((m) =>
    m.id === messageId
      ? ({
          ...m,
          ...(typeof patch === 'function' ? patch(m) : patch),
        } as Message)
      : m,
  )
}

/**
 * Upsert one transcript item into the ordered message list:
 * - replaces the entry's existing segment range in place (or appends at the
 *   end — appends only ever happen at the active leaf);
 * - absorbs transient state (and locally-created duplicate rows) by
 *   `functionCallId`;
 * - pairs `function_result` entries into their function-call row;
 * - infers `running` for unpaired function calls while the session is
 *   `working` (the real backend emits no execution start/end events, so
 *   the transcript shape is the only in-flight signal).
 */
export function applyEntryUpsert(
  messages: Message[],
  item: TranscriptItem,
  opts?: { sessionId?: string; streaming?: boolean; working?: boolean },
): Message[] {
  // function_result: fill the matching call row instead of inserting.
  if (item.message?.role === 'function_result') {
    // An elided result settles the row without an output: the call is over
    // (not running, not held), and the body is a placeholder until a range
    // read brings the whole entry. The result's `function_id` is the real
    // target — the harness resolves `agent_call` before recording it —
    // so a wrapper-named placeholder learns its label here. A whole result
    // clears the flag once the arguments are here too: overlapping range
    // reads can land the result first, and a row without its `input` is
    // still a placeholder (the output rides along until the call lands).
    const elided = item.elided === true
    const { brief, revision } = item
    const result = item.message
    const rows = rowsOfResult(
      messages,
      result.function_call_id,
      item.entry_id,
      opts?.sessionId,
    )
    // A hidden call's result has no row to fill and gets none of its own.
    if (isHiddenFunctionId(result.function_id)) {
      const kept = messages.filter(
        (m) =>
          !rows.has(m) ||
          // A call of its own, cut off with the same id.
          (m.role === 'function-call' && isEntryRow(m) && !m.unresolvedTarget),
      )
      return kept.length === messages.length ? messages : kept
    }
    const settled: FcallPatch = {
      running: false,
      pendingApproval: false,
      resultEntryId: item.entry_id,
      ...(revision === undefined ? {} : { resultRevision: revision }),
    }
    const patch = (row: FunctionCallMessage): FcallPatch => {
      const held = row.resultRevision
      const known = revision !== undefined && held !== undefined
      const changed = known && revision !== held
      // Reads and events overlap: this one is from before what the row has.
      if (known && revision < held) return {}
      const failed: FcallPatch =
        elided && result.is_error
          ? { failed: true }
          : row.failed
            ? { failed: false }
            : {}
      if (!elided) {
        // A row made from the result itself has no call to wait for.
        const callToCome =
          row.unloaded &&
          (row.input === undefined || row.inputExcerpt) &&
          row.id !== item.entry_id
        return {
          ...settled,
          ...failed,
          output: functionResultOutput(result),
          brief: undefined,
          ...(callToCome ? {} : { unloaded: false }),
        }
      }
      // A re-read page elides a result this window already holds: the output
      // stays, and so does the settled label. Not when the result has changed
      // since: the row then reads it again.
      if (row.output !== undefined && !changed) return settled
      return {
        ...settled,
        ...failed,
        ...(row.output === undefined ? {} : { output: undefined }),
        unloaded: true,
        brief: brief ?? (changed || result.is_error ? undefined : row.brief),
        // A concrete call may name the machine as well as the function.
        functionId: row.unresolvedTarget ? result.function_id : row.functionId,
        unresolvedTarget: false,
      }
    }
    const { messages: patched, found } = applyFcallPatch(
      messages,
      result.function_call_id,
      patch,
      rows,
    )
    if (found) return patched
    // Fallback (assistant snapshot lost): standalone row carrying the result.
    const row: FunctionCallMessage = {
      id: item.entry_id,
      role: 'function-call',
      functionId: result.function_id,
      input: undefined,
      ...(elided
        ? {
            unloaded: true,
            ...(brief ? { brief } : {}),
            ...(result.is_error ? { failed: true } : {}),
          }
        : { output: functionResultOutput(result) }),
      resultEntryId: item.entry_id,
      resultRevision: revision,
      functionCallId: result.function_call_id,
      sessionId: opts?.sessionId,
      createdAt: result.timestamp,
    }
    return [...messages, row]
  }

  let segments = entrySegments(item, opts?.sessionId)

  // Carry over transient/local state for function-call segments and drop the
  // locally-created rows they replace (pending-approval fallback rows, which
  // have non-entry ids).
  const absorbedLocalIds = new Set<string>()
  segments = segments.map((segment) => {
    if (segment.role !== 'function-call' || !segment.functionCallId)
      return segment
    const rows = rowsOfCallId(messages, segment.functionCallId, opts?.sessionId)
    const existing =
      rows.find((row) => belongsToEntry(row.id, item.entry_id)) ??
      rows
        .filter((row) => !isEntryRow(row) && !isFromBefore(messages, row))
        .at(-1)
    if (!existing) return segment
    if (!belongsToEntry(existing.id, item.entry_id))
      absorbedLocalIds.add(existing.id)
    return carryLiveCall(segment, existing)
  })

  // While the session is working, an unpaired call (no result yet, not held
  // for approval) is in flight: surface the running state. Pairing a
  // `function_result` flips it off; `clearTransientFlags` sweeps leftovers
  // when the session leaves `working`.
  if (opts?.working) {
    segments = segments.map((segment) => {
      if (
        segment.role !== 'function-call' ||
        segment.running ||
        segment.pendingApproval ||
        segment.output !== undefined ||
        // No output because the page left it out, not because the call is
        // still going: a placeholder must never pulse.
        segment.unloaded
      )
        return segment
      return { ...segment, running: true }
    })
  }

  // Preserve optimistic-only fields when replacing a user message in place.
  // Snapshot-derived attachments (collapsed `<attached-file>` blocks) win —
  // they are the durable truth; optimistic chips only fill the gap.
  segments = segments.map((segment) => {
    if (segment.role !== 'user') return segment
    if (segment.attachments) return segment
    const existing = messages.find(
      (m): m is UserMessage => m.role === 'user' && m.id === segment.id,
    )
    if (!existing?.attachments) return segment
    return { ...segment, attachments: existing.attachments }
  })

  if (opts?.streaming) {
    const last = segments[segments.length - 1]
    if (last && (last.role === 'assistant' || last.role === 'thought')) {
      segments = [
        ...segments.slice(0, -1),
        { ...last, streaming: true } as Message,
      ]
    }
  }

  segments = segments.map((segment) =>
    segment.role === 'thought'
      ? timeThought(
          segment,
          messages.find(
            (m): m is ThoughtMessage =>
              m.role === 'thought' && m.id === segment.id,
          ),
        )
      : segment,
  )

  const withoutAbsorbed = absorbedLocalIds.size
    ? messages.filter((m) => !absorbedLocalIds.has(m.id))
    : messages

  const firstIdx = withoutAbsorbed.findIndex((m) =>
    belongsToEntry(m.id, item.entry_id),
  )
  if (firstIdx === -1) {
    return segments.length > 0
      ? [...withoutAbsorbed, ...segments]
      : withoutAbsorbed
  }
  const before = withoutAbsorbed.slice(0, firstIdx)
  const after = withoutAbsorbed
    .slice(firstIdx)
    .filter((m) => !belongsToEntry(m.id, item.entry_id))
  return [...before, ...segments, ...after]
}

/**
 * Put the rows around `entryId`, just upserted, in the stored order: the rows
 * of its ancestors, its own, then those of its descendants. Live events are
 * unordered (two entries written within a few ms often swap), so an entry can
 * land after its child. `parents` maps every live entry to its parent, also
 * those without a row of their own (a function result). Nothing moves when the
 * events came in order.
 */
export function inChainOrder(
  messages: Message[],
  entryId: string,
  parents: ReadonlyMap<string, string>,
): Message[] {
  const before = new Set<string>()
  for (
    let id = parents.get(entryId);
    id && id !== entryId && !before.has(id);
    id = parents.get(id)
  )
    before.add(id)
  const children = new Map<string, string[]>()
  for (const [id, parent] of parents) {
    const siblings = children.get(parent)
    if (siblings) siblings.push(id)
    else children.set(parent, [id])
  }
  // Grows while it is walked: children, then their children.
  const after = new Set([entryId])
  for (const id of after)
    for (const child of children.get(id) ?? []) after.add(child)

  const rank = (m: Message) => {
    const id = entryIdOfMessage(m.id)
    return before.has(id) ? 0 : id === entryId ? 1 : 2
  }
  // The stretch to mend: from the first row of the entry or a descendant to
  // the last one of the entry or an ancestor.
  const first = messages.findIndex((m) => after.has(entryIdOfMessage(m.id)))
  let last = messages.length - 1
  while (last > first && rank(messages[last]) === 2) last--
  if (first === -1 || last === first) return messages
  return [
    ...messages.slice(0, first),
    ...messages.slice(first, last + 1).sort((a, b) => rank(a) - rank(b)),
    ...messages.slice(last + 1),
  ]
}

/** Full hydration: fold the active path into an ordered message list. */
export function transcriptToMessages(
  items: TranscriptItem[],
  sessionId?: string,
  opts?: { working?: boolean },
): Message[] {
  // Only the last assistant entry can carry in-flight calls; unpaired calls
  // in earlier entries are historical (interrupted turns) and must not
  // pulse. Result entries folded after it clear the calls that completed.
  let lastAssistantIdx = -1
  if (opts?.working) {
    for (let i = items.length - 1; i >= 0; i--) {
      if (items[i].message?.role === 'assistant') {
        lastAssistantIdx = i
        break
      }
    }
  }
  let messages: Message[] = []
  for (const [i, item] of items.entries()) {
    messages = applyEntryUpsert(messages, item, {
      sessionId,
      working: i === lastAssistantIdx,
    })
  }
  return messages
}

/**
 * Put an older page in front of the loaded window. The page is folded on its
 * own (its runs are whole, so results pair inside it) and then dropped in
 * above; a message the window already holds is left out of the older part,
 * since the anchor entry can sit on both sides of a page boundary and a
 * duplicate row would render twice. The live tail is untouched.
 */
export function prependTranscript(
  messages: Message[],
  items: TranscriptItem[],
  sessionId?: string,
): Message[] {
  if (items.length === 0) return messages
  const held = new Set(messages.map((m) => m.id))
  const older = transcriptToMessages(items, sessionId).filter(
    (m) => !held.has(m.id),
  )
  return older.length > 0 ? [...older, ...messages] : messages
}

/** A clock this far apart from the record's is not the same machine's. */
const THOUGHT_ANCHOR_MAX_MS = 10 * 60_000

/**
 * How long a thought took. The record keeps no timing: a thinking block has
 * only its text. So the window times a thought it watches stream, and keeps
 * that duration through later re-reads of the same entry. A thought only ever
 * seen settled (history, a reload) keeps `durationMs: 0` and reads "Thought".
 *
 * Providers often hand thinking over in one piece once it is done, so the
 * first frame that shows it is not when it began. A thought that opens its
 * reply (block 0) began with the model call, which is the entry's timestamp;
 * that is the start, unless the two clocks disagree past belief. Any other
 * thought starts when the window first saw it.
 */
export function timeThought(
  next: ThoughtMessage,
  prior: ThoughtMessage | undefined,
  now = Date.now(),
): ThoughtMessage {
  const { startedAt: _dropped, ...settled } = next
  if (next.durationMs > 0) return settled
  if (prior && prior.durationMs > 0) {
    return { ...settled, durationMs: prior.durationMs }
  }
  if (next.streaming) {
    if (prior?.startedAt !== undefined) {
      return { ...next, startedAt: prior.startedAt }
    }
    const sinceCall = now - next.createdAt
    const opensReply =
      next.id.endsWith(':0') &&
      sinceCall >= 0 &&
      sinceCall < THOUGHT_ANCHOR_MAX_MS
    return { ...next, startedAt: opensReply ? next.createdAt : now }
  }
  if (prior?.startedAt !== undefined) {
    return { ...settled, durationMs: Math.max(1, now - prior.startedAt) }
  }
  return settled
}

/** Clear transient streaming/running flags (turn over, abort, error). */
export function clearTransientFlags(messages: Message[]): Message[] {
  let changed = false
  const next = messages.map((m) => {
    // A thought still streaming when the turn ends settles here: no later
    // frame will arrive to time it.
    if (m.role === 'thought' && (m.streaming || m.startedAt !== undefined)) {
      changed = true
      return timeThought({ ...m, streaming: false }, m)
    }
    if (m.role === 'assistant' && m.streaming) {
      changed = true
      return { ...m, streaming: false }
    }
    if (m.role === 'function-call' && m.running) {
      changed = true
      return { ...m, running: false }
    }
    return m
  })
  return changed ? next : messages
}
