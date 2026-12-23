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
  /** Why nobody gets them, or nobody can tell who does, in the worker's words. */
  why: string | null
  /** The names of the ones that are down, and get them once they are back. */
  waiting: readonly string[]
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
  /** Other workers that send memories to a model by settings of their own; `sure`: they run here, and not only may. */
  others: readonly { name: string; sure: boolean }[]
}

const STATES: readonly unknown[] = ['off', 'ready', 'blocked', 'unavailable']

const words = (raw: unknown): string[] => (Array.isArray(raw) ? raw.flatMap((x) => text(x) ?? []) : [])
const readOthers = (raw: unknown): Sends['others'] =>
  (Array.isArray(raw) ? raw : []).flatMap((x) => {
    const { worker, state } = fields(x)
    const name = text(worker)
    return name ? [{ name, sure: state === 'connected' }] : []
  })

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
    waiting: words(f.waiting),
    failed: text(f.last_error),
    waits: text(f.backfill_error),
  }
}

/** Null: not an answer to go by. */
export function readSends(raw: unknown): Sends | null {
  const f = fields(raw)
  const [learning, meaning] = [readGoes(f.extraction), readGoes(f.embeddings)]
  return learning && meaning
    ? { only: f.local_only === true, learning, meaning, others: readOthers(f.other_senders) }
    : null
}

/** `sentence-transformers/all-MiniLM-L6-v2@e4ce9877` is `all-MiniLM-L6-v2` to a person, and `openai::gpt-5` is `gpt-5`. */
export const modelName = (id: string): string => id.split('::').pop()?.split('/').pop()?.split('@')[0] || id

/** The computer the engine runs on, which need not be the one in the person's hands. */
export const THERE = 'the engine’s computer'
/** Text goes to it, and the router does not say what it is. */
export const NAMELESS = 'a provider it can’t name'

/** Nobody gets the calls, though it is set to make them. */
export const stopped = (g: Goes): boolean => g.state === 'blocked' || g.state === 'unavailable'
const LONGEST = 200
/** The worker's own words, as a sentence. */
export const told = (words: string): string => {
  const plain = words.replace(/^local-only mode: /, '')
  // What begins with a function's id, or a worker's, stays as that is written.
  const said = /^(\S*::|llm-router\b)/.test(plain) ? plain : capital(plain)
  const whole = said.length > LONGEST ? `${said.slice(0, LONGEST)}…` : said
  return /[.!?…]$/.test(whole) ? whole : `${whole}.`
}

/** While nobody learns from chats: they are stepped past where only a model there may, and not where one is down (`MISSED`). */
const UNLEARNT = {
  blocked: 'New chats teach it nothing',
  unavailable: 'It is not learning from new chats now',
} as const
/** The Queue tries a chat three times in some seconds, and then keeps it aside. */
export const MISSED =
  'A chat that ends meanwhile is learnt from with its next message, or once its message is put back in the Queue.'

/** What does not work of it now, in a line, and under it why; null: all of it does, or it is set so. */
export function wrong({ learning, meaning }: Sends): { said: string; why: string } | null {
  const said = [
    learning.state === 'blocked' || learning.state === 'unavailable'
      ? UNLEARNT[learning.state]
      : learning.failed
        ? 'It could not learn from the last chat'
        : '',
    stopped(meaning) || meaning.failed ? 'Memories come up by their words alone' : '',
  ].filter(Boolean)
  if (!said.length) return null
  const causes = [learning, meaning].flatMap((g) => {
    const words = stopped(g) ? g.why : g.failed
    return words ? [told(words)] : []
  })
  return { said: said[0], why: [...said.slice(1).map((s) => `${s} too.`), ...new Set(causes)].join(' ') }
}

const leaves = (g: Goes): boolean => g.state === 'ready' && g.where !== 'local'
/** Whom its text goes to, away from the engine's computer: each once. */
const outside = (s: Sends): string[] => [
  ...new Set([s.learning, s.meaning].filter(leaves).map((g) => g.name ?? NAMELESS)),
]

/** What the calls are for: the ones of both that `which` takes. */
const purposes = (s: Sends, which: (g: Goes) => boolean): string =>
  [which(s.learning) ? 'to learn from chats' : '', which(s.meaning) ? 'to compare by meaning' : '']
    .filter(Boolean)
    .join(', and ')

/** Who gets its text, in a line, and under it for what, or what else there is to know of it. */
export function goings(s: Sends): { to: string; more: string } {
  const names = outside(s)
  const isReady = (g: Goes) => g.state === 'ready'
  const set = (g: Goes) => g.state !== 'off'
  const inside = purposes(s, isReady) ? `To models on ${THERE}` : 'To no model'
  // Of whom the line names: what is off, or done elsewhere, does not go there.
  const what = purposes(s, leaves) || purposes(s, isReady) || purposes(s, set)
  const other = s.others[0]
  return {
    // Free to use any, it uses the first that can: another one tomorrow.
    to: names.length ? `To ${names.join(' and ')}` : `${inside}${what && !s.only ? ', for now' : ''}`,
    more: !other
      ? capital(what) || 'It is set to use none'
      : other.sure
        ? `And ${other.name} can send memories to another`
        : `It can’t tell if ${other.name} sends them on`,
  }
}

/** What another worker does with them, which nothing here changes. */
export const beyond = ({ name, sure }: Sends['others'][number]): string =>
  sure
    ? `${name} runs on this engine too. It can send memories to the model in its own settings, wherever that is, and this switch does not cover it.`
    : `It can’t tell whether ${name} runs on this engine. If it does, it can send memories to the model in its own settings, wherever that is: this switch does not cover it.`

/** Who gets them once back: in place of the one that does now, if one does. */
const back = (g: Goes): string => `${g.waiting.join(' or ')} once it answers again`

/** Whom one of the two goes to with any provider allowed, now or later; null: to none that is not there. */
function bound(g: Goes): string | null {
  if (g.state === 'off') return null
  const now = leaves(g) ? (g.name ?? NAMELESS) : null
  if (g.waiting.length) return now ? `${now}, or ${back(g)}` : back(g)
  return stopped(g) ? 'the first provider that can do it' : now
}

/** One of the two that goes to a model there: free to use any, it is another's as soon as the router picks another. */
const stays = (what: string, g: Goes): string =>
  g.state === 'ready' && !leaves(g)
    ? `${what} stay on ${THERE} as things are, but from then on any provider this engine has may get them.`
    : ''

/** What would leave once anything may be used, and to whom: read before it is let go. */
export function leaving({ learning, meaning }: Sends): string {
  const [learns, compares] = [bound(learning), bound(meaning)]
  const said = [
    // A chat that ended while the model there was down waits, and goes to whoever learns next.
    learns
      ? `New chats, and any still waiting, with the memories and rules near them, go to ${learns}, to learn from.`
      : '',
    compares ? `Every memory, and what chats ask, goes to ${compares}, to compare by meaning.` : '',
  ].filter(Boolean)
  if (!said.length)
    return `Nothing leaves ${THERE} as things are, but from then on any provider this engine has may get it.`
  return [...said, stays('New chats', learning), stays('Memories, and what chats ask,', meaning)]
    .filter(Boolean)
    .join(' ')
}
