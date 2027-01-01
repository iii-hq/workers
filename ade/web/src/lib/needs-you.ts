import { useSyncExternalStore } from 'react'
import {
  listPendingApprovals,
  startApprovalEventsSubscription,
} from '@/lib/backend/approval-events-live'
import { serialRefresh } from '@/lib/backend/serial-refresh'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import type { PendingApprovalRecord } from '@/types/iii-agent-event'

/**
 * What the agents are waiting for a person to decide, across every chat: the
 * calls held by the approval gate and the open question cards. The list says
 * it on the chat's row, so nobody opens a chat to learn what it wants.
 */
export interface NeedsYou {
  kind: 'approval' | 'question'
  /** What is asked, as one question: "Run npm test in api?". */
  text: string
}

export type NeedsYouBySession = ReadonlyMap<string, NeedsYou>

interface AskEntry {
  session_id?: unknown
  asked_at?: unknown
  questions?: unknown
}

const ON_ASK_FNS = ['harness::on-ask', 'harness::on-ask-settled']
const ASK_HANDLER = 'iii::console::needs_you_ask_changed'
const ASK_PAGE = 200

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const text = (value: unknown): string | null =>
  typeof value === 'string' && value.trim() ? value.trim() : null

const folderName = (path: string) =>
  path.replace(/\/+$/, '').split('/').pop() || path

/** A held call as one question: what would run, or what would be let in. */
export function approvalQuestion(
  record: Pick<
    PendingApprovalRecord,
    'function_id' | 'arguments_excerpt' | 'kind' | 'access_request'
  >,
): string {
  const root = text(record.access_request?.requested_root)
  if (record.kind === 'filesystem_access' && root)
    return `Allow access to ${folderName(root)}?`
  const input = isRecord(record.arguments_excerpt)
    ? record.arguments_excerpt
    : {}
  const program = text(input.command) ?? text(input.cmd)
  if (program) {
    const args = Array.isArray(input.args)
      ? input.args.filter((arg): arg is string => typeof arg === 'string')
      : []
    const command = [program, ...args].join(' ').replace(/\s+/g, ' ')
    const folder = text(input.cwd)
    return folder
      ? `Run ${command} in ${folderName(folder)}?`
      : `Run ${command}?`
  }
  return `Allow ${record.function_id}?`
}

/**
 * One line per session. A held call comes first (the turn stands still on
 * it), the oldest of them, since that is the one on show in the chat. A call
 * held in a sub-agent is answered in the chat that started it, so that chat
 * says it too.
 */
export function needsYouBySession(
  approvals: readonly PendingApprovalRecord[],
  asks: readonly AskEntry[],
): NeedsYouBySession {
  const found = new Map<string, NeedsYou>()
  const add = (id: unknown, entry: NeedsYou) => {
    if (typeof id === 'string' && !found.has(id)) found.set(id, entry)
  }
  const parents: [unknown, NeedsYou][] = []
  for (const record of [...approvals].sort(
    (a, b) => a.pending_at - b.pending_at,
  )) {
    const entry: NeedsYou = {
      kind: 'approval',
      text: approvalQuestion(record),
    }
    add(record.session_id, entry)
    parents.push([record.session_metadata?.parent_session_id, entry])
  }
  for (const [id, entry] of parents) add(id, entry)
  for (const ask of asks) {
    const first = Array.isArray(ask.questions) ? ask.questions[0] : undefined
    const question = isRecord(first) ? text(first.question) : null
    if (question) add(ask.session_id, { kind: 'question', text: question })
  }
  return found
}

async function readOpenAsks(
  client: Pick<IiiClient, 'call'>,
): Promise<AskEntry[]> {
  const entries: AskEntry[] = []
  let cursor: string | undefined
  do {
    const reply = await client.call<{
      entries?: AskEntry[]
      cursor?: unknown
    } | null>('harness::ask::list', {
      state: 'open',
      limit: ASK_PAGE,
      ...(cursor ? { cursor } : {}),
    })
    if (Array.isArray(reply?.entries)) entries.push(...reply.entries)
    cursor = text(reply?.cursor) ?? undefined
  } while (cursor)
  return entries
}

/** Either source may be missing (no gate, an older harness): the other counts. */
async function readNeedsYou(
  client: Pick<IiiClient, 'call'>,
): Promise<NeedsYouBySession> {
  const [approvals, asks] = await Promise.all([
    listPendingApprovals(client).catch(() => []),
    readOpenAsks(client).catch(() => []),
  ])
  return needsYouBySession(approvals, asks)
}

const same = (a: NeedsYouBySession, b: NeedsYouBySession) =>
  a.size === b.size &&
  [...a].every(([id, entry]) => {
    const other = b.get(id)
    return other?.kind === entry.kind && other.text === entry.text
  })

const NONE: NeedsYouBySession = new Map()
let current = NONE
let stop: (() => void) | null = null
const listeners = new Set<() => void>()

function show(next: NeedsYouBySession) {
  if (same(current, next)) return
  current = next
  for (const listener of listeners) listener()
}

function start(): () => void {
  const offs: (() => void)[] = []
  let stopped = false
  getIiiClient()
    .then((client) => {
      if (stopped) return
      const loader = serialRefresh(() => readNeedsYou(client), show)
      offs.push(
        loader.reset,
        startApprovalEventsSubscription(client, undefined, {
          onCreated: loader.refresh,
          onResolved: loader.refresh,
        }),
      )
      ON_ASK_FNS.forEach((functionId, index) => {
        const handler = `${ASK_HANDLER}_${index}`
        offs.push(
          client.on(handler, loader.refresh),
          client.observe(functionId, `${handler}::${client.browserId}`),
        )
      })
      // The first state arrives at once, and every reconnect reads again.
      offs.push(
        client.addConnectionStateListener((state) => {
          if (state === 'connected') loader.refresh()
        }),
      )
    })
    .catch(() => {})
  return () => {
    stopped = true
    for (const off of offs) {
      try {
        off()
      } catch {
        // The SDK is already disposed.
      }
    }
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  stop ??= start()
  return () => {
    listeners.delete(listener)
    if (listeners.size > 0) return
    stop?.()
    stop = null
    current = NONE
  }
}

const idle = () => () => {}

/** What each chat is waiting for, while `live` (the real backend). Shared:
 *  the list, its tab and a badge ask the engine once. */
export function useNeedsYou(live: boolean): NeedsYouBySession {
  return useSyncExternalStore(
    live ? subscribe : idle,
    () => (live ? current : NONE),
    () => NONE,
  )
}
