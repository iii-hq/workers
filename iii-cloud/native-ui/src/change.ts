/**
 * A change, from a person's yes to what became of it. One place knows that,
 * for every change there is: it was done, it was refused, or nobody knows.
 * Only what was refused is said as over, with its reason. After an answer
 * that got lost it says that it may have gone through, reads again by itself,
 * and then says which.
 */

import { createSignal, iii, type JsonObject, untrack } from '@iii-dev/native-ui'
import { isNo, isSilent } from './model/became'
import { MINUTE, SECOND, why } from './model/words'
import { answered, ask, FN, toast } from './store'

// ── One at a time ───────────────────────────────────────────────────────────

const [busy, setBusy] = createSignal<ReadonlySet<string>>(new Set())
/** Whether an action is on its way: a second tap waits for the first. */
export const isBusy = (key: string): boolean => busy().has(key)

async function once<T>(key: string, act: () => Promise<T>): Promise<T | null> {
  if (untrack(busy).has(key)) return null
  if (!iii.env.online) {
    toast('The engine isn’t connected', 'error')
    return null
  }
  setBusy((all) => new Set(all).add(key))
  try {
    return await act()
  } finally {
    setBusy((all) => {
      const next = new Set(all)
      next.delete(key)
      return next
    })
  }
}

// ── What is sent ────────────────────────────────────────────────────────────

/** For how long a question that got no answer may still be the one that is asked again. */
const OPEN = 5 * MINUTE
/**
 * The key of a change, the same one while nobody knows what became of it:
 * asked again it is one change and not two. It ends with the answer, with a
 * reading that shows what became of it, or after a few minutes: to a key it
 * knows iii cloud says what it said the first time, and does nothing.
 */
const keys = new Map<string, { key: string; at: number }>()
const keyOf = (change: string): string => {
  const known = keys.get(change)
  if (known && Date.now() - known.at < OPEN) return known.key
  const key = `native-${Date.now()}-${Math.floor(Math.random() * 1e9)}`
  keys.set(change, { key, at: Date.now() })
  return key
}

export type Write = (
  /** What tells this change from another: the same words are the same change. */
  change: string,
  path: string,
  body?: JsonObject,
  /** `GET` is of what only a person may be given: it changes nothing. */
  method?: 'POST' | 'PATCH' | 'DELETE' | 'GET',
  /** What was on the screen: iii cloud refuses it when that changed since. */
  match?: string | null,
  query?: JsonObject,
) => Promise<unknown>
const write: Write = async (change, path, body, method = 'POST', match, query) => {
  try {
    const answer = answered(
      await ask(FN.write, {
        method,
        path,
        ...(method === 'GET' ? {} : { idempotency_key: keyOf(change) }),
        ...(body ? { body } : {}),
        ...(match ? { if_match: match } : {}),
        ...(query ? { query } : {}),
      }),
    )
    keys.delete(change)
    return answer
  } catch (e) {
    if (isNo(e)) keys.delete(change)
    throw e
  }
}

// ── What became of it ───────────────────────────────────────────────────────

/** What became of it, and how it is said. */
export type Came<T> =
  | { is: 'done'; gave: T; says: string }
  | { is: 'refused'; error: unknown; says: string }
  /** `later`: which it was, once a reading shows it; null: nobody could tell, or it was asked again meanwhile. */
  | { is: 'not_known'; says: string; later: Promise<Came<T> | null> }
export const isDone = (came: Came<unknown> | null): boolean => came?.is === 'done'

export interface Change<T> {
  /** One at a time by this, and what `isBusy` is asked. */
  key: string
  /** What it is, after `No answer about`: `going back to #56`. */
  about: string
  /** What is so when it wasn't done, before the reason: `Couldn’t go back to #56`. */
  not: string
  /** Read just before: why nothing is sent any more. */
  moved?: () => Promise<string | null | false | undefined>
  /** Whoever sends to iii cloud is given how: each change has its key there. */
  send: (write: Write) => Promise<T>
  /** What is so now. */
  done: (gave: T) => string
  /** Whether it was done, by a new reading: what it gave, false when it wasn't, null where that can't be told yet. */
  look?: () => Promise<T | false | null>
  /** From when on a reading without it means that it wasn't done. */
  sure?: number
  /** Where a person sees it, where no reading here can tell. */
  see?: string
  /** A refusal in its own words. */
  refused?: (code: string, reason: string) => string | null | undefined | false
  /** Nothing stays of it but its answer: without one it wasn't done. */
  idle?: boolean
  /** Never said again, whoever says it. */
  hide?: string
  /** What is read again, whatever became of it. */
  read?: () => void
  /** What the caller says itself, of what is known at once. */
  own?: 'done' | 'all'
  /** What wasn't done, among what else is to be said of it. */
  among?: (text: string) => string
}

/** After how long each it is looked at again: soon at first, and then every minute. */
const LOOKS = [2, 4, 9, 15, 20, 30, 40, 60, 60, 60].map((s) => s * SECOND)
const SURE = 45 * SECOND
/** When each was last sent: what became of an earlier try is the newer one's to say. */
const tries = new Map<string, number>()
/** Several things may have one key, of which one is changed at a time. */
const whatOf = (c: Pick<Change<never>, 'key' | 'about'>): string => `${c.key} ${c.about}`

export const change = <T>(c: Change<T>): Promise<Came<T> | null> =>
  once(c.key, async (): Promise<Came<T>> => {
    const [asked, names] = [Date.now(), [] as string[]]
    const say = (said: string, ok = false) => {
      const text = ok || !c.among ? said : c.among(said)
      if (c.own === 'all') return ok ? text : ended(text)
      if (!ok || !c.own) toast(text, ok ? 'success' : 'error')
      return text
    }
    let sent = false
    try {
      const moved = await c.moved?.()
      if (moved) return { is: 'refused', error: null, says: say(`${moved}. Nothing was sent.`) }
      sent = true
      tries.set(whatOf(c), asked)
      const gave = await c.send((name, ...rest) => {
        names.push(name)
        return write(name, ...rest)
      })
      return { is: 'done', gave, says: say(c.done(gave), true) }
    } catch (error) {
      const reason = c.hide && why(error).includes(c.hide) ? 'iii cloud didn’t take it' : why(error)
      if (!sent || c.idle || isNo(error)) {
        const code = String((error as { code?: unknown } | null)?.code)
        return { is: 'refused', error, says: say(c.refused?.(code, reason) || `${c.not}: ${reason}`) }
      }
      const open = isSilent(error) ? `No answer about ${c.about}` : `No clear answer about ${c.about}: ${reason}`
      // What was sent may be a secret: it isn't kept for as long as this is looked at.
      const { send: _, hide: __, ...rest } = c
      return {
        is: 'not_known',
        says: say(`${open}. It may have gone through${c.look ? '' : `: look at ${c.see} before you try again`}.`),
        later: c.look ? follow(rest, asked, names) : Promise.resolve(null),
      }
    } finally {
      c.read?.()
    }
  })

/** On a page a reason is a sentence among others; in passing it stands alone, and ends without a dot. */
export const ended = (text: string): string => text.replace(/\.?$/, '.')

/** Reads until it is known what became of it, and says it. */
async function follow<T>(
  c: Omit<Change<T>, 'send' | 'hide'>,
  asked: number,
  names: readonly string[],
): Promise<Came<T> | null> {
  const sure = c.sure ?? SURE
  const over = () => tries.get(whatOf(c)) !== asked
  for (let i = 0; i < LOOKS.length || Date.now() - asked < sure + MINUTE; i++) {
    await new Promise<void>((on) => void setTimeout(on, LOOKS[i] ?? MINUTE))
    if (over()) return null
    const gave = (await c.look?.().catch(() => null)) ?? null
    if (over()) return null
    if (gave === null || (gave === false && Date.now() - asked < sure)) continue
    for (const name of names) keys.delete(name)
    c.read?.()
    const says = gave === false ? `${c.not}: it didn’t go through` : `It went through. ${c.done(gave)}`
    toast(says, gave === false ? 'error' : 'success')
    return gave === false ? { is: 'refused', error: null, says: ended(says) } : { is: 'done', gave, says }
  }
  toast(`Still no answer about ${c.about}. Look at it before you try again.`, 'error')
  return null
}
