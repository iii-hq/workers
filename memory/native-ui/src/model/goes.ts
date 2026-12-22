/** Where the memory's text goes: what `memory::providers` answers, and the sentences the pages make of it. */

import { fields, text } from './api'
import { capital } from './words'

/** One of the two things it calls a model for, and who gets the calls. */
export interface Goes {
  /** `blocked`: it may use only what runs on the engine's computer, and nothing there will do. */
  state: 'off' | 'ready' | 'blocked' | 'unavailable'
  id: string | null
  name: string | null
  model: string | null
  /** The router's word for it; `unknown` is taken as leaving. */
  where: 'local' | 'remote' | 'unknown'
  /** Why nobody gets them, in the worker's words. */
  why: string | null
  /** The last call failed, and how. */
  failed: string | null
  /** Why some memories are not compared by meaning yet. */
  waits: string | null
}

export interface Sends {
  /** Only what runs on the engine's computer may be used. */
  only: boolean
  /** Chats, to learn from. */
  learning: Goes
  /** Memories and questions, to compare by meaning. */
  meaning: Goes
}

const STATES: readonly unknown[] = ['off', 'ready', 'blocked', 'unavailable']

function readGoes(raw: unknown): Goes | null {
  const f = fields(raw)
  if (!STATES.includes(f.state)) return null
  const id = text(f.provider)
  return {
    state: f.state as Goes['state'],
    id,
    name: text(f.provider_name) ?? id,
    model: text(f.model),
    where: f.locality === 'local' || f.locality === 'remote' ? f.locality : 'unknown',
    why: text(f.detail),
    failed: text(f.last_error),
    waits: text(f.backfill_error),
  }
}

/** Null: not an answer to go by. */
export function readSends(raw: unknown): Sends | null {
  const f = fields(raw)
  const [learning, meaning] = [readGoes(f.extraction), readGoes(f.embeddings)]
  return learning && meaning ? { only: f.local_only === true, learning, meaning } : null
}

/** `sentence-transformers/all-MiniLM-L6-v2@e4ce9877` is `all-MiniLM-L6-v2` to a person, and `openai::gpt-5` is `gpt-5`. */
export const modelName = (id: string): string => id.split('::').pop()?.split('/').pop()?.split('@')[0] || id

/** The computer the engine runs on, which need not be the one in the person's hands. */
export const THERE = 'the engine’s computer'
const ADD_ONE = `Add a model it can use on ${THERE}, or allow others.`

/** Nobody gets the calls, though it is set to make them. */
export const stopped = (g: Goes): boolean => g.state === 'blocked' || g.state === 'unavailable'
const LONGEST = 200
/** The worker's own words, as a sentence. */
export const told = (words: string): string => {
  const plain = capital(words.replace(/^local-only mode: /, ''))
  const whole = plain.length > LONGEST ? `${plain.slice(0, LONGEST)}…` : plain
  return /[.!?…]$/.test(whole) ? whole : `${whole}.`
}

/** What does not work of it now, in a line, and under it why or what to do; null: all of it does, or it is set so. */
export function wrong({ learning, meaning }: Sends): { said: string; why: string } | null {
  const said = [
    stopped(learning) ? 'New chats teach it nothing' : learning.failed ? 'It could not learn from the last chat' : '',
    stopped(meaning) || meaning.failed ? 'Memories come up by their words alone' : '',
  ].filter(Boolean)
  if (!said.length) return null
  const causes = [learning, meaning].flatMap((g) => {
    if (g.state === 'blocked') return [ADD_ONE]
    const words = g.state === 'unavailable' ? g.why : g.failed
    return words ? [told(words)] : []
  })
  return { said: said[0], why: [...said.slice(1).map((s) => `${s} too.`), ...new Set(causes)].join(' ') }
}

const leaves = (g: Goes): boolean => g.state === 'ready' && g.where !== 'local'
/** Whom its text goes to, away from the engine's computer: each once. */
export const outside = (s: Sends): string[] => [
  ...new Set([s.learning, s.meaning].filter(leaves).map((g) => g.name ?? 'a provider')),
]

/** What would leave once anything may be used, and to whom: read before it is let go. */
export function leaving(would: Sends): string {
  const { learning, meaning } = would
  const said = [
    leaves(learning) ? `New chats, with the memories and rules near them, go to ${learning.name}, to learn from.` : '',
    leaves(meaning) ? `Every memory, and what chats ask, goes to ${meaning.name}, to compare by meaning.` : '',
  ].filter(Boolean)
  if (!said.length)
    return `Nothing leaves ${THERE} as things are, but from then on any provider this engine has may get it.`
  return said.join(' ')
}
