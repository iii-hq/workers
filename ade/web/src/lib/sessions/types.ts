/**
 * session-manager wire types — the subset of the contract in
 * `session-manager/architecture/integration.md` the console consumes.
 */

import type { AttachmentMeta } from '@/lib/attachments/store'

export type SessionStatus = 'idle' | 'working' | 'done' | 'error'

export type ContentBlock =
  | { type: 'text'; text: string }
  /**
   * `data` is empty when the read asked for `include_image_data: false` and
   * the block names its stored original in `attachment_id`; the bytes are
   * then fetched on demand. A block without `attachment_id` always carries
   * its bytes inline — there is nowhere else to get them from.
   */
  | { type: 'image'; mime: string; data: string; attachment_id?: string }
  /**
   * A reference to bytes session-manager keeps (`session::put-attachment`),
   * never the bytes themselves. The harness strips it before the model sees
   * the message; the console draws a chip from it and fetches on demand.
   */
  | {
      type: 'file'
      attachment_id: string
      name: string
      mime: string
      size: number
    }
  | { type: 'thinking'; text: string; signature?: string }
  | {
      type: 'function_call'
      id: string
      function_id: string
      arguments: unknown
    }
  | {
      type: 'function_result'
      function_call_id: string
      content: ContentBlock[]
      is_error?: boolean
    }

export type AgentMessage =
  | { role: 'user'; content: ContentBlock[]; timestamp: number }
  | {
      role: 'assistant'
      content: ContentBlock[]
      stop_reason: 'end' | 'length' | 'function_call' | 'aborted' | 'error'
      native_stop_reason?: string
      error_message?: string
      /** The agent worker that ran the turn, when it names itself. */
      agent?: string
      /**
       * Still streaming: `stop_reason` is a placeholder until the final write.
       * Left set when the writer died mid-stream and its turn is no longer running.
       */
      streaming?: boolean
      model: string
      provider: string
      timestamp: number
    }
  | {
      role: 'function_result'
      function_call_id: string
      function_id: string
      content: ContentBlock[]
      details: unknown
      is_error: boolean
      timestamp: number
    }
  | {
      role: 'custom'
      custom_type: string
      content: ContentBlock[]
      display?: string
      details?: unknown
      timestamp: number
    }

/** `SessionMeta.kind`: who the session is for. Fixed at creation. */
export type SessionKind = 'user' | 'automation' | 'e2e'

/** One harness of `SessionMeta.earlier_harnesses`. */
export type EarlierHarness = {
  harness: string
  /** The session's `message_count` when it last left this harness. */
  message_count: number
}

export type SessionMeta = {
  session_id: string
  title: string
  description: string
  status: SessionStatus
  status_reason?: string
  /**
   * Why the last turn failed, as a code (`llm.usage_limit`, with the limit's
   * reset when the provider said it). Only on `error`; absent from an older
   * session-manager or harness.
   */
  status_failure?: { code: string; resets_at_ms?: number }
  /**
   * Who the session is for. Absent from a session-manager that predates
   * kinds — read it as `user`.
   */
  kind?: SessionKind
  /**
   * The harness that runs the session (`iii`, `claude-code`), set at
   * creation (session-manager 1.4.0) and changed only by `harness::switch`.
   * Absent from older sessions and older session-managers: read
   * `metadata.agent`, else `iii` (`sessionHarnessId`).
   */
  harness?: string
  /**
   * The harnesses that ran the session before a `harness::switch`, each once,
   * the one that ran last at the end. The current one is in it too after a
   * chat came back to it. Absent when there are none and from an older
   * session-manager.
   */
  earlier_harnesses?: EarlierHarness[]
  /** App-defined; console keys coexist with harness linkage/presentation. */
  metadata?: Record<string, unknown>
  forked_from?: string
  /**
   * Unsent composer input parked via `session::set-draft` (event-silent,
   * never bumps `updated_at`); absent when nothing is parked.
   */
  draft?: string
  /**
   * Attachments parked alongside `draft` (uploaded while composing, referenced
   * by `session::set-draft { attachment_ids }`); absent when none. A page
   * refresh rebuilds the composer chips from these.
   */
  draft_attachments?: AttachmentMeta[]
  created_at: number
  updated_at: number
  message_count: number
}

/**
 * One row of `session::messages` / `session::messages-tail` /
 * `session::messages-range` — exactly one of `message` / `custom`.
 *
 * `elided` marks a placeholder inside a collapsed activity run on a tail
 * page: the assistant keeps its text and every `function_call` id + function
 * id but `arguments: {}` — an `agent_call` call keeps its string
 * `function` + `description` (the row's label) and drops only `payload` — and
 * a `function_result` keeps its pairing fields with `content: []`. It says
 * "fetch me later through `session::messages-range`", never "this message was
 * that small".
 *
 * With `brief`, only the result's content and details were left out, because
 * the read asked for the briefs of that function's long results.
 */
export type TranscriptItem = {
  entry_id: string
  /** Known for a live entry; a read is already in chain order. */
  parent_id?: string | null
  message?: AgentMessage
  custom?: { custom_type: string; data: unknown }
  origin?: Record<string, unknown>
  elided?: boolean
  brief?: ResultBrief
  /** Of a function result, when the read asked with `brief_results`. */
  revision?: number
}

/**
 * What a closed row needs of a long result that did not fail: the shape of
 * the whole, texts cut to their first and last line, lists at their length
 * with the first items, no pictures.
 */
export type ResultBrief = {
  /** JSON bytes of the whole `content` and `details`. */
  bytes: number
  content: unknown[]
  details: unknown
}

/** session-manager's event functions, observed with `input.session_id` filters. */
export const SESSION_FUNCTIONS = [
  'session::on-created',
  'session::on-message-added',
  'session::on-message-updated',
  'session::on-message-streamed',
  'session::on-result-brief',
  'session::on-status-changed',
  'session::on-meta-updated',
  'session::on-deleted',
] as const

export type SessionFunction = (typeof SESSION_FUNCTIONS)[number]

// Event payloads (per the event table in integration.md §5).

export type SessionCreatedEvent = {
  session_id: string
  title: string
  description: string
  status: SessionStatus
  forked_from?: string
  created_at: number
}

export type MessageAddedEvent = {
  session_id: string
  entry_id: string
  parent_id: string | null
  message?: AgentMessage
  custom?: { custom_type: string; data: unknown }
  origin?: Record<string, unknown>
  timestamp: number
} & InBrief

export type MessageUpdatedEvent = {
  session_id: string
  entry_id: string
  message: AgentMessage
  revision: number
  origin?: Record<string, unknown>
  timestamp: number
} & InBrief

/** A long result without its content and details, from `ResultBriefEvent`. */
type InBrief = Pick<TranscriptItem, 'elided' | 'brief'>

/**
 * A function result was appended (`revision` 0) or changed. Newer than the
 * other events: an older session-manager never sends it.
 */
export type ResultBriefEvent = MessageUpdatedEvent & {
  parent_id: string | null
}

/**
 * What one write to a streaming reply changed. The write that ends it is a
 * `MessageUpdatedEvent` alone. Newer than the other events: an older
 * session-manager never sends it.
 */
export type MessageStreamedEvent = {
  session_id: string
  entry_id: string
  revision: number
  /** The revision `changes` apply to; absent when they hold every block. */
  after?: number
  /** How many content blocks the message has now. */
  blocks: number
  changes: Array<
    /** `append` goes on the block's `text`, which was `at` long before. */
    | { index: number; at: number; append: string }
    | { index: number; block: ContentBlock }
  >
  timestamp: number
}

export type StatusChangedEvent = {
  session_id: string
  status: SessionStatus
  previous_status: SessionStatus
  status_reason?: string
  /** `SessionMeta.status_failure` after this change. */
  status_failure?: SessionMeta['status_failure']
  timestamp: number
}

export type MetaUpdatedEvent = {
  session_id: string
  title: string
  description: string
  metadata?: Record<string, unknown>
  timestamp: number
  /**
   * The session's stored harness after this write, on every meta write and
   * not only on a switch. When it is absent, keep the harness you hold: an
   * older session-manager omits it, and a session without a recorded harness
   * omits it too. Clear the local model, effort and speed only when `harness`
   * is present and differs from the harness you hold.
   */
  harness?: string
  /**
   * `SessionMeta.earlier_harnesses` after this write. When it is absent, keep
   * the ones you hold: a switch never empties them.
   */
  earlier_harnesses?: EarlierHarness[]
}

export type SessionDeletedEvent = {
  session_id: string
  timestamp: number
}
