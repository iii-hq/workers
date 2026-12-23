/** Who can draw a canvas: the conversations that are open, and the places where a new one can begin. */

import { type Agent, each, type Json, list, obj, readAgent, str } from './api'
import { type Clock, whenText } from './time'

export interface Agents {
  now: Agent | null
  conversations: readonly { session: string; title: string; harness: string; busy: boolean; updatedAt: number }[]
  /** There are more than the ones told: words of a title find them. */
  more: boolean
  harnesses: readonly {
    id: string
    name: string
    trouble: string | null
    accounts: readonly { id: string; name: string; default: boolean }[]
  }[]
}

export function readAgents(v: unknown): Agents {
  const o = obj(v)
  if (!o) throw new Error('the worker answered something else')
  return {
    now: readAgent(o.now),
    conversations: each(o.conversations, (c) => {
      const session = str(c.session_id)
      const updatedAt = typeof c.updated_at === 'number' ? c.updated_at : 0
      return session
        ? { session, title: str(c.title) ?? 'A conversation', harness: str(c.harness) ?? '', busy: !!c.busy, updatedAt }
        : null
    }),
    more: o.more === true,
    harnesses: each(o.harnesses, (h) => {
      const id = str(h.id)
      return id
        ? {
            id,
            name: str(h.name) ?? id,
            trouble: str(h.trouble),
            accounts: each(h.accounts, (a) => {
              const account = str(a.id)
              return account ? { id: account, name: str(a.name) ?? account, default: a.default === true } : null
            }),
          }
        : null
    }),
  }
}

/** Somebody a canvas can be handed to. */
export interface Choice {
  key: string
  title: string
  line: string
  /** Why not now. */
  trouble: string | null
  /** What the button calls it. */
  name: string
  to: { session_id: string } | { harness: string; account?: string }
}

/** A new chat in each harness, once for each of its accounts, the one it takes by itself first. */
export const newChats = (agents: Agents): Choice[] =>
  agents.harnesses.flatMap((h): Choice[] => {
    const one = { title: 'A new chat', trouble: h.trouble, name: h.name }
    if (!h.accounts.length || h.trouble) return [{ ...one, key: h.id, line: h.name, to: { harness: h.id } }]
    return [...h.accounts]
      .sort((a, b) => Number(b.default) - Number(a.default))
      .map((a) => ({
        ...one,
        key: `${h.id} ${a.id}`,
        line: `${h.name}, account ${a.name}`,
        to: { harness: h.id, account: a.id },
      }))
  })

/** The conversations that are open, but the one that has the canvas. */
export const openChats = (agents: Agents, clock: Clock | null, now: number): Choice[] =>
  agents.conversations
    .filter((c) => c.session !== agents.now?.session)
    .map((c) => {
      const harness = agents.harnesses.find((h) => h.id === c.harness)?.name ?? c.harness
      const when = c.busy ? 'busy now' : `last used ${whenText(clock, c.updatedAt, now)}`
      return {
        key: c.session,
        title: c.title,
        line: [harness, when].filter(Boolean).join(', '),
        trouble: null,
        name: c.title,
        to: { session_id: c.session },
      }
    })

/** The canvas is somebody else's now. */
export interface Handed {
  agent: Agent
  /** Null: nobody said. */
  reaches: boolean | null
  whyNot: string | null
  /** The round the one before was drawing. */
  stopped: number | null
}

export function readHanded(v: unknown): Handed | null {
  const o = obj(v)
  const agent = readAgent(o?.agent)
  const notes: Json | null = obj(o?.notes)
  return agent
    ? {
        agent,
        reaches: typeof notes?.reach_you === 'boolean' ? notes.reach_you : null,
        whyNot: str(notes?.why_not),
        stopped: typeof o?.stopped === 'number' ? o.stopped : null,
      }
    : null
}

/** What was settled for the canvas, a line each. */
export const readAgreed = (v: unknown): string[] =>
  list(obj(v)?.lines).filter((line): line is string => typeof line === 'string' && line.trim() !== '')
