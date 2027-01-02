/**
 * A change, from a person's yes to what became of it. One place knows that,
 * for every change there is: it was done, it was refused, or nobody knows.
 * Only what was refused is said as over, with its reason. After an answer
 * that got lost it says that it may have gone through, reads again by itself,
 * and then says which.
 */

import { createSignal, iii, type JsonObject, untrack } from '@iii-dev/native-ui'
import { list, num, obj, str } from './model/api'
import { isHere, isNo, isSilent, lasts, Meanwhile } from './model/became'
import { sameList } from './model/same'
import { capital, DAY, MINUTE, many, SECOND, why } from './model/words'
import { again, answered, ask, FN, inFront, toast } from './store'

// ── One at a time ───────────────────────────────────────────────────────────

const [busy, setBusy] = createSignal<ReadonlySet<string>>(new Set())
/** Whether an action is on its way: a second tap waits for the first. And whether one was isn't known before `resume`. */
export const isBusy = (key: string): boolean => !begun() || busy().has(key)

async function once<T>(keys: readonly string[], act: () => Promise<T>): Promise<T | null> {
  if (keys.some((k) => untrack(busy).has(k))) return null
  if (!iii.env.online) {
    toast('The engine isn’t connected', 'error')
    return null
  }
  setBusy((all) => new Set([...all, ...keys]))
  try {
    await begins
    return await act()
  } finally {
    setBusy((all) => new Set([...all].filter((x) => !keys.includes(x))))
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

/** What is waited for: which button asked for it, what it was, and until when. */
interface Wait {
  by: string
  about: string
  until: number
}
const [looking, setLooking] = createSignal<ReadonlyMap<string, Wait>>(new Map())
const waitOf = (locks: readonly string[]) => locks.map((x) => looking().get(x)).find((w) => w)
/**
 * What a button says while one of these is still looked for, and isn't asked
 * again until then; null: it is free. `by`: the button's own key. At another
 * door it says what is waited for.
 */
export function waitsFor(by: string, ...locks: readonly string[]): string | null {
  const w = waitOf(locks.length ? locks : [by])
  return !w ? null : w.by === by ? `No answer yet. ${upTo(w)}` : `Waiting for the answer about ${w.about}`
}
const upTo = (w: Wait): string =>
  `Looking for up to ${many(Math.max(1, Math.ceil((w.until - Date.now()) / MINUTE)), 'minute')}.`

// ── What this device keeps of it ────────────────────────────────────────────

/** How it is looked for once this script starts again: ids and names, never what was sent. */
export type Find = JsonObject
/**
 * The iii app lets this script go a minute after it was left. What was asked
 * by then is kept, so that the same press is the same change: what it is
 * called, its key, where, since when and until when. Never what is in it, nor
 * anything made of that: where its name alone doesn't tell it from another
 * (`blind`), the same press may be another change, and waits.
 */
interface Rec extends Wait {
  what: string
  /** null: nothing proves that the same press is the same change. */
  key: string | null
  on: string | null
  /** The person who asked for it, by id; null: that wasn't read by then. */
  who: string | null
  /** What waits for it. */
  lock: string | null
  find: Find | null
  sent: number
  /** It didn't go through: only its key counts, until then. */
  over: number | null
}
const KEPT = 'changes'
/** Nobody who holds a button waits longer for what is kept. */
const PATIENCE = 2 * SECOND
const soon = (p: Promise<unknown>): Promise<unknown> =>
  Promise.race([p.catch(() => null), new Promise((on) => void setTimeout(on, PATIENCE))])

const kept = new Map<string, Rec>()
const save = () =>
  soon(kept.size ? iii.storage.set(KEPT, [...kept.values()] as unknown as JsonObject[]) : iii.storage.remove(KEPT))
/** `as`: under what it is kept. */
const forget = (what: string, as = what): void => {
  open.delete(what)
  if (kept.delete(as)) void save()
}

/** Who is signed in, once that is read. */
let me: string | null = null
/** What else is another person's, once that one signs in. */
export const leaves: (() => void)[] = []
/** Another person has nothing to do with what the one before asked for: it isn't waited for any more, nor told, nor kept. */
export function signedIn(who: string): void {
  if (who === me) return
  // All that was asked for since this script started was another person's too, whatever is known of it.
  const had = me
  if (had) {
    open.clear()
    for (const leave of leaves) leave()
  }
  me = who
  const theirs = [...kept].filter(([, r]) => isTheirs(r) || (had && !r.who))
  for (const [as] of theirs) {
    kept.delete(as)
    open.delete(as)
  }
  if (!theirs.length) return
  const locks = [...kept.values()].map((r) => r.lock)
  setLooking((all) => new Map([...all].filter(([x]) => locks.includes(x))))
  void save()
}
const isTheirs = (r: Rec): boolean => !!me && !!r.who && r.who !== me

const [begun, setBegun] = createSignal(false)
let begins: Promise<void> | null = null
/** Reads what was waited for when the script was let go, and goes on with it. `lookFor`: a new reading for it. */
export function resume(lookFor: (find: Find, on: string) => () => Promise<unknown>): void {
  begins ??= soon(
    iii.storage.get(KEPT).then((raw) => {
      for (const r of list(raw).map(obj)) if (isRec(r)) goOn(r, r.find && lookFor(r.find, r.on ?? ''))
      if (list(raw).length > kept.size) void save()
    }),
  ).then(() => void setBegun(true))
}
const isRec = (r: Partial<Rec> | null): r is Rec =>
  !!(r && str(r.what) && str(r.by) && str(r.about) && num(r.sent) && num(r.until))
function goOn(r: Rec, look: (() => Promise<unknown>) | null): void {
  const at = Date.now()
  if (open.has(r.what) || at - r.sent > DAY || at > (r.over ?? at) || isTheirs(r)) return
  kept.set(r.what, r)
  const it: Open = { key: r.key ?? '', tries: 1, by: {}, look: look ?? (async () => null), until: r.over ?? undefined }
  open.set(r.what, it)
  if (r.over) return
  // By a clock that went back it would be looked for all that time too.
  const until = Math.min(look ? Math.max(r.until, at + 30 * SECOND) : r.until, at + (r.until - r.sent))
  if (r.lock) wait(r.lock, { ...r, until })
  const { by: key, about, on, lock: alone } = r
  void follow<unknown>({ key, about, on, alone, not: capital(about), read: again }, it, [r.what], until, until, -1)
}
const wait = (lock: string, w: Wait) => setLooking((all) => new Map(all).set(lock, w))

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
  /** It makes one more each time it is asked: none of this name again until it is known what became of it, by what `waitsFor` is asked. */
  alone?: string
  /** What tells it from another is what is in it, and that is kept nowhere: once this script starts again it waits its time. */
  blind?: boolean
  /** How it is looked for by then. */
  find?: () => Find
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
const LOOKS = [2, 4, 9, 15, 20, 30, 40].map((s) => s * SECOND)
/** For how long at most, in whole minutes: once it is sure, what can't be read is asked for once more. */
const most = (sure: number): number => Math.ceil(sure / MINUTE) * MINUTE

export const change = <T>(c: Change<T>): Promise<Came<T> | null> =>
  once(c.alone ? [c.key, c.alone] : [c.key], async (): Promise<Came<T> | null> => {
    const before = untrack(() => waitOf(c.alone ? [c.alone, c.key] : [c.key]))
    if (before) {
      toast(
        named(c.on, `No answer yet about ${before.about}. ${untrack(() => upTo(before))} Nothing was sent.`),
        'error',
      )
      return null
    }
    let [what, asked] = [c.what ?? c.key, 0]
    const [from, pressed] = [untrack(inFront), Date.now()]
    const stays = () => Date.now() - pressed < STAYS && sameList(from, untrack(inFront))
    const say = (said: string, ok = false) => {
      const text = ok || !c.among ? said : c.among(said)
      if (c.own === 'all') return ok ? text : ended(text)
      if (!ok || !c.own) toast(stays() ? text : named(c.on, text), ok ? 'success' : 'error')
      return text
    }
    const as = () => (c.blind ? c.key : what)
    const sure = c.sure ?? lasts()
    /** Before it is sent. */
    const keep = async (key: string | null) => {
      const [at, had] = [Date.now(), kept.get(as())]
      kept.set(as(), {
        what: as(),
        key,
        by: c.key,
        about: c.about,
        on: c.on ?? null,
        who: me,
        lock: c.alone ?? (c.blind ? c.key : null),
        find: had?.find ?? c.find?.() ?? null,
        sent: at,
        until: at + most(sure),
        over: null,
      })
      await save()
    }
    let sent = false
    try {
      const moved = await c.moved?.()
      if (moved) return { is: 'refused', error: null, says: say(`${moved}. Nothing was sent.`) }
      sent = true
      if (c.blind) await keep(null)
      asked = Date.now()
      const gave = await c.send(async (name, ...rest) => {
        what = name
        const { key } = openOf(what)
        if (!c.blind && !c.idle) await keep(key)
        asked = Date.now()
        return write(key, ...rest)
      })
      forget(what, as())
      return { is: 'done', gave, says: say(c.done(gave), true) }
    } catch (error) {
      const reason = c.hide && why(error).includes(c.hide) ? 'iii cloud didn’t take it' : why(error)
      if (!sent || c.idle || isNo(error)) {
        // What never left says nothing of a try before it: that one is still looked for.
        if (sent && !(isHere(error) && open.get(what)?.tries)) forget(what, as())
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
      const until = asked + most(sure)
      if (!c.look) forget(what, as())
      else if (c.alone) wait(c.alone, { by: c.key, about: c.about, until })
      return {
        is: 'not_known',
        says: say(`${lost}. It may have gone through${c.look ? '' : `: look at ${c.see} before you try again`}.`),
        later: c.look ? follow(rest, it, [what, as()], asked + sure, until) : Promise.resolve(null),
      }
    } finally {
      c.read?.()
    }
  })

/** For so long who pressed a button looks at what it does. */
const STAYS = 5 * SECOND
/** What is said of a place by who may look at another one. */
export const named = (on: string | null | undefined, text: string): string =>
  !on || text.includes(on) ? text : `${on}: ${text}`
/** On a page a reason is a sentence among others; in passing it stands alone, and ends without a dot. */
export const ended = (text: string): string => text.replace(/\.?$/, '.')

/** Reads until it is known what became of it, and says it. `sure`: from then on what shows nowhere wasn't done. */
async function follow<T>(
  c: Omit<Change<T>, 'send' | 'done' | 'alone' | 'on'> & {
    done?: Change<T>['done']
    alone?: string | null
    on?: string | null
  },
  it: Open,
  [what, as = what]: readonly [string, string?],
  sure: number,
  until: number,
  /** -1: at once. */
  first = 0,
): Promise<Came<T> | null> {
  const { by } = it
  const over = () => open.get(what) !== it || it.by !== by
  /** It is asked again just now: what comes of that is known first. */
  const again = () => untrack(busy).has(c.key)
  const end = (no = false) => {
    const had = kept.get(as)
    if (!no) forget(what, as)
    else {
      it.until = Date.now() + LATE
      // Without its key it is nothing to keep.
      if (had?.key) kept.set(as, { ...had, over: it.until })
      else kept.delete(as)
      void save()
    }
    setLooking((all) => new Map([...all].filter(([x]) => x !== (c.alone ?? c.key))))
  }
  let i = first
  do {
    // Once just when it is sure, and once at the end, not up to a minute later.
    const ends = [sure, until].map((t) => t - Date.now()).filter((left) => left > 0)
    if (i >= 0) await new Promise<void>((on) => void setTimeout(on, Math.min(LOOKS[i] ?? MINUTE, ...ends)))
    i++
    if (over()) return null
    const gave = again() ? null : (((await it.look?.().catch(() => null)) ?? null) as T | false | null | Meanwhile)
    if (over()) return null
    const no = gave === false || gave instanceof Meanwhile
    if (again() || gave === null || (no && Date.now() < sure)) continue
    end(no)
    c.read?.()
    const did = () =>
      c.done
        ? `It went through. ${c.done(gave as T)}${c.either && it.tries > 1 ? `. ${c.either}` : ''}`
        : `${c.not}: it went through`
    const says = gave === false ? `${c.not}: it didn’t go through` : gave instanceof Meanwhile ? gave.says : did()
    toast(named(c.on, says), no ? 'error' : 'success')
    return no ? { is: 'refused', error: null, says: ended(says) } : { is: 'done', gave: gave as T, says }
  } while (Date.now() < until || again())
  end()
  toast(named(c.on, `No answer came about ${c.about}. Look at it before you try again.`), 'error')
  return null
}
