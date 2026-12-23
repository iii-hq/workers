/**
 * A change, from a person's yes to what became of it. One place knows that,
 * for every change there is: it was done, it was refused, or nobody knows.
 * Only what was refused is said as over, with its reason. After an answer
 * that got lost it says that it may have gone through, reads again by itself,
 * and then says which.
 */

import { createSignal, iii, type JsonObject, untrack } from '@iii-dev/native-ui'
import { isHere, isNo, isSilent, lasts, Meanwhile } from './model/became'
import { sameList } from './model/same'
import { MINUTE, SECOND, why } from './model/words'
import { answered, ask, FN, inFront, toast } from './store'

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
    setBusy((all) => new Set([...all].filter((x) => x !== key)))
  }
}

// ── What is sent ────────────────────────────────────────────────────────────

/**
 * A change nobody knows the end of, by the words that tell it from another.
 * Asked again it has the same key, and so it is one change and not two. And it
 * is looked for as it was when it was asked first: what is read before a
 * second try has already what the first one did. Both end together: with an
 * answer, with a reading that shows it was done, or when nobody looks any more.
 * To a key it knows iii cloud says what it said then, and does nothing.
 */
interface Open {
  key: string
  look?: () => Promise<unknown>
  /** How many got no answer, and the last of them, which says what becomes of it. */
  tries: number
  by?: object
  /** It was said not to have gone through. Until then a second one is still the same: should iii cloud take the first one after all, it is one change. */
  until?: number
}
const LATE = 10 * MINUTE
const open = new Map<string, Open>()
const openOf = (what: string): Open => {
  const had = open.get(what)
  const it = (had && Date.now() < (had.until ?? Infinity) && had) || {
    key: `native-${Date.now()}-${Math.floor(Math.random() * 1e9)}`,
    tries: 0,
  }
  open.set(what, it)
  return it
}

const [looking, setLooking] = createSignal<ReadonlySet<string>>(new Set())
/** Whether one of these is still looked for: what makes one more each time isn't asked again until then. */
export const isLooking = (...alone: readonly string[]): boolean => alone.some((x) => looking().has(x))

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
type Sent = Parameters<Write> extends [string, ...infer Rest] ? Rest : never
const write = async (key: string, ...[path, body, method = 'POST', match, query]: Sent): Promise<unknown> =>
  answered(
    await ask(FN.write, {
      method,
      path,
      ...(method === 'GET' ? {} : { idempotency_key: key }),
      ...(body ? { body } : {}),
      ...(match ? { if_match: match } : {}),
      ...(query ? { query } : {}),
    }),
  )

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
  /** Where no `write` says it: what tells it from another. */
  what?: string
  /** It makes one more each time it is asked: not again until it is known what became of it, by what `isLooking` is asked. */
  alone?: string
  /** Where it is: said with what became of it, once the person may be looking at something else. */
  on?: string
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
  /** Said after it where another try may have sent something else, and nobody can tell which of them it was. */
  either?: string
  /** Whether it was done, by a new reading: what it gave, false when it wasn't, null where that can't be told yet, and what somebody else did instead. */
  look?: () => Promise<T | false | null | Meanwhile>
  /** How long after it was sent a reading without it means that it wasn't done. */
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

export const change = <T>(c: Change<T>): Promise<Came<T> | null> =>
  once(c.key, async (): Promise<Came<T> | null> => {
    if (c.alone && untrack(looking).has(c.alone)) return null
    let [what, asked] = [c.what ?? c.key, 0]
    const [from, pressed] = [untrack(inFront), Date.now()]
    const stays = () => Date.now() - pressed < STAYS && sameList(from, untrack(inFront))
    const say = (said: string, ok = false) => {
      const text = ok || !c.among ? said : c.among(said)
      if (c.own === 'all') return ok ? text : ended(text)
      if (!ok || !c.own) toast(stays() ? text : named(c.on, text), ok ? 'success' : 'error')
      return text
    }
    let sent = false
    try {
      const moved = await c.moved?.()
      if (moved) return { is: 'refused', error: null, says: say(`${moved}. Nothing was sent.`) }
      sent = true
      asked = Date.now()
      const gave = await c.send((name, ...rest) => {
        what = name
        return write(openOf(name).key, ...rest)
      })
      open.delete(what)
      return { is: 'done', gave, says: say(c.done(gave), true) }
    } catch (error) {
      const reason = c.hide && why(error).includes(c.hide) ? 'iii cloud didn’t take it' : why(error)
      if (!sent || c.idle || isNo(error)) {
        // What never left says nothing of a try before it: that one is still looked for.
        if (sent && !(isHere(error) && open.get(what)?.tries)) open.delete(what)
        const code = String((error as { code?: unknown } | null)?.code)
        return { is: 'refused', error, says: say(c.refused?.(code, reason) || `${c.not}: ${reason}`) }
      }
      const lost = isSilent(error) ? `No answer about ${c.about}` : `No clear answer about ${c.about}: ${reason}`
      // What was sent may be a secret: it isn't kept for as long as this is looked at.
      const { send: _, hide: __, ...rest } = c
      const it = openOf(what)
      it.look ??= c.look
      it.tries++
      it.by = {}
      it.until = undefined
      if (!c.look) open.delete(what)
      if (c.look && c.alone) setLooking((all) => new Set(all).add(c.alone as string))
      return {
        is: 'not_known',
        says: say(`${lost}. It may have gone through${c.look ? '' : `: look at ${c.see} before you try again`}.`),
        later: c.look ? follow(rest, it, what, asked) : Promise.resolve(null),
      }
    } finally {
      c.read?.()
    }
  })

/** For so long who pressed a button looks at what it does. */
const STAYS = 5 * SECOND
/** What is said of a place by who may look at another one. */
export const named = (on: string | undefined, text: string): string =>
  !on || text.includes(on) ? text : `${on}: ${text}`
/** On a page a reason is a sentence among others; in passing it stands alone, and ends without a dot. */
export const ended = (text: string): string => text.replace(/\.?$/, '.')

/** Reads until it is known what became of it, and says it. */
async function follow<T>(
  c: Omit<Change<T>, 'send' | 'hide'>,
  it: Open,
  what: string,
  asked: number,
): Promise<Came<T> | null> {
  const [sure, by] = [asked + (c.sure ?? lasts()), it.by]
  const over = () => open.get(what) !== it || it.by !== by
  /** It is asked again just now: what comes of that is known first. */
  const again = () => untrack(busy).has(c.key)
  const end = (no = false) => {
    if (no) it.until = Date.now() + LATE
    else open.delete(what)
    setLooking((all) => new Set([...all].filter((x) => x !== c.alone)))
  }
  for (let i = 0; i < LOOKS.length || Date.now() < sure + MINUTE; i++) {
    const [wait, left] = [LOOKS[i] ?? MINUTE, sure - Date.now()]
    // Once just when it is sure, and not up to a minute later.
    await new Promise<void>((on) => void setTimeout(on, left > 0 && left < wait ? left : wait))
    if (over()) return null
    const gave = again() ? null : (((await it.look?.().catch(() => null)) ?? null) as T | false | null | Meanwhile)
    if (over()) return null
    const no = gave === false || gave instanceof Meanwhile
    if (again() || gave === null || (no && Date.now() < sure)) continue
    end(no)
    c.read?.()
    const did = () => `It went through. ${c.done(gave as T)}${c.either && it.tries > 1 ? `. ${c.either}` : ''}`
    const says = gave === false ? `${c.not}: it didn’t go through` : gave instanceof Meanwhile ? gave.says : did()
    toast(named(c.on, says), no ? 'error' : 'success')
    return no ? { is: 'refused', error: null, says: ended(says) } : { is: 'done', gave: gave as T, says }
  }
  end()
  toast(named(c.on, `Still no answer about ${c.about}. Look at it before you try again.`), 'error')
  return null
}
