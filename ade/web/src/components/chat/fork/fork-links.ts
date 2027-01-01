import { createContext } from 'react'
import { entryAnchorMessageId } from '@/lib/turn-anchor'
import type { Conversation, Message } from '@/types/chat'

/** The copies of a chat and where it was itself copied from, by row. */
export interface ForkLinks {
  /**
   * Forks at the reply with this entry id. Absent where a chat can't be. The
   * same reply again, while its copy is being made, is the same fork.
   */
  fork?: (entryId: string) => Promise<unknown>
  /** The replies a copy is being made of right now, each with its row. */
  forking: ReadonlyMap<string, string | null>
  unfinished: Unfinished | null
  original: Original | null
  /** Under which rows copies of this chat were made, oldest first. */
  copies: ReadonlyMap<string, readonly string[]>
}

export interface Original {
  id: string
  /** The reply it was copied up to. Unknown for a copy from long ago. */
  entryId?: string
  /** The last copied row, which the line stands under; null: none is loaded. */
  under: string | null
  /** The folder the copy works in. */
  folder: string | null
}

export const ForkContext = createContext<ForkLinks | null>(null)

type Fork = Pick<
  Conversation,
  | 'id'
  | 'forkedFrom'
  | 'forkPoint'
  | 'createdAt'
  | 'sessionMetadata'
  | 'workingDir'
>

/** A side chat is a copy too, with marks and a panel of its own. */
function isFork(chat: Fork): boolean {
  return Boolean(chat.forkedFrom) && !chat.sessionMetadata?.side_chat_of
}

/** The last reply or message up to `at`: only there a line can stand. */
function saidUpTo(messages: readonly Message[], at: number): string | null {
  for (let index = at; index >= 0; index--) {
    const row = messages[index]
    if (row.role === 'user' || (row.role === 'assistant' && !row.personOnly))
      return row.id
  }
  return null
}

/**
 * The row a copy was cut at: the entry's own, or the reply above it when a
 * copy ends with a call's result. Null while it isn't loaded. A copy made
 * before `fork_point` was kept names no entry: the last row older than it.
 */
export function rowOf(
  messages: readonly Message[],
  entryId: string | undefined,
  madeAt: number,
): string | null {
  if (!entryId) {
    let at = messages.length - 1
    while (at >= 0 && messages[at].createdAt >= madeAt) at--
    return saidUpTo(messages, at)
  }
  const anchor = entryAnchorMessageId(messages, entryId)
  if (!anchor) return null
  // A reply split around its calls has several rows; its line is the last's.
  let at = messages.findIndex((m) => m.id === anchor)
  const isOf = (id: string) => id === entryId || id.startsWith(`${entryId}:`)
  while (at + 1 < messages.length && isOf(messages[at + 1].id)) at++
  return saidUpTo(messages, at)
}

/** Where `chat` was copied from; `null` for one that is no fork. */
export function originalOf(
  chat: Fork & Pick<Conversation, 'messages'>,
): Original | null {
  if (!isFork(chat) || !chat.forkedFrom) return null
  const point = chat.forkPoint
  return {
    id: chat.forkedFrom,
    ...(point ? { entryId: point.source_entry_id } : {}),
    under: rowOf(chat.messages, point?.entry_id, chat.createdAt),
    folder: chat.workingDir ?? null,
  }
}

/** The rows of `chat` that copies in `known` were made at, as pairs. */
export function copiesOf(
  chat: Pick<Conversation, 'id' | 'messages'>,
  known: readonly Fork[],
): [string, string[]][] {
  const under = new Map<string, string[]>()
  const copies = known.filter((c) => isFork(c) && c.forkedFrom === chat.id)
  copies.sort((a, b) => a.createdAt - b.createdAt)
  for (const copy of copies) {
    const entry = copy.forkPoint?.source_entry_id
    const row = rowOf(chat.messages, entry, copy.createdAt)
    if (row) under.set(row, [...(under.get(row) ?? []), copy.id])
  }
  return [...under]
}

/** What the running turn wrote: no copy can end there. */
export interface Unfinished {
  /** The time of the last message to it. */
  since: number
  /** A message can join a running turn, with replies on both sides. */
  turn: string | null
}

const TURN = /^e_(t_[^_]+)_/

export function unfinishedOf(
  messages: readonly Message[],
  working: boolean,
): Unfinished | null {
  if (!working) return null
  let turn: string | null = null
  for (let at = messages.length - 1; at >= 0; at--) {
    const { id, role, createdAt, turnId } = messages[at]
    if (role === 'user') return { since: createdAt, turn }
    turn ??= turnId ?? TURN.exec(id)?.[1] ?? null
  }
  return { since: 0, turn }
}

export function isForkReply(
  message: Message,
  unfinished: Unfinished | null,
): boolean {
  if (message.role !== 'assistant' || message.personOnly) return false
  if (!unfinished) return true
  const { since, turn } = unfinished
  if (turn && message.turnId) return message.turnId !== turn
  return (
    message.createdAt < since && (!turn || !message.id.startsWith(`e_${turn}_`))
  )
}
