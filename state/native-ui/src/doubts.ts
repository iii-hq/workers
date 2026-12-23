/**
 * The keys whose value is not certain: what was heard of them does not add up,
 * a read failed, or this app has just written them. The store is asked for all
 * of them together, once what may still be on its way has come, and seldom: on
 * Redis a read holds the worker's only connection.
 */

import { createSignal, iii } from '@iii-dev/native-ui'
import { type PageRead, readable, state } from './api'
import { byteOrder } from './json'

/** Changes made together are heard within this, in ms. */
const SETTLE = 150
/** Keys asked for in one call. */
const MAX_ASKED = 100
/** One call a second at most, and a tenth of the time, however long a storm; never a pause longer than `MAX_PAUSE`. */
const EVERY = 1000
const SHARE = 10
const MAX_PAUSE = 30_000
/** In doubt for longer than this, in ms, and the page no longer says it is live. */
const PATIENCE = 3000
const NEVER = Number.POSITIVE_INFINITY

/** Somebody who shows keys of a scope. */
export interface Doubter {
  scope(): string
  /** Not now: a page that has them is on its way. It calls `go` once it came. */
  busy?(): boolean
  /** The store is being asked for `keys`: what to do with the part of them it answers. `checked`: were not in doubt. */
  asked(keys: readonly string[]): (page: PageRead, keys: readonly string[], checked: ReadonlySet<string>) => void
  failed?(why: string): void
}

export interface Doubts {
  /** Asks what a key holds, soon; `now`: somebody waits for it. */
  doubt(who: Doubter, key: string, now?: boolean): void
  /**
   * Asks too, after the keys in doubt: what is shown is most likely right, and
   * the page is no less live while it waits.
   */
  check(who: Doubter, key: string): void
  /** The key is certain again. */
  settle(who: Doubter, key: string): void
  /** `who` shows nothing anymore. */
  forget(who: Doubter): void
  go(): void
  /** A key is in doubt for longer than a person would forgive. */
  readonly late: () => boolean
}

export const idOf = (scope: string, key: string) => JSON.stringify([scope, key])
/** This app's write of a key that is not over: a read before it is would show the value from before. */
export const writing = new Map<string, Promise<unknown>>()

/**
 * The writes of one key go one after the other: a second tap must not overtake
 * the first, nor a save land after the key was deleted and make it again.
 */
export function inTurn<T>(scope: string, key: string, write: () => Promise<T>): Promise<T> {
  const id = idOf(scope, key)
  const mine = (writing.get(id) ?? Promise.resolve()).then(write)
  const over = mine.then(
    () => {},
    () => {},
  )
  writing.set(id, over)
  void over.then(() => {
    if (writing.get(id) === over) writing.delete(id)
  })
  return mine
}

interface Doubt {
  /** Never, for one that is only checked. */
  since: number
  /** The store is being asked for it, and nothing was heard of it since. */
  asked: boolean
  /** The store is being asked for it, and it was only to be checked since: that is all there is to do after an answer. */
  checkAfter?: boolean
}

export function createDoubts(): Doubts {
  const open = new Map<Doubter, Map<string, Doubt>>()
  const [late, setLate] = createSignal(false)
  let timer: number | undefined
  let lateTimer: number | undefined
  let asking = false
  let urgent = false
  let failures = 0
  /** No call before this, epoch ms. */
  let rested = 0

  const each = (seen: (who: Doubter, key: string, doubt: Doubt, out: Promise<unknown> | undefined) => void) => {
    for (const [who, keys] of open) {
      const scope = who.scope()
      for (const [key, doubt] of keys) seen(who, key, doubt, writing.get(idOf(scope, key)))
    }
  }

  const look = () => {
    clearTimeout(lateTimer)
    lateTimer = undefined
    let first = NEVER
    each((_, _key, doubt, out) => {
      if (!out) first = Math.min(first, doubt.since)
    })
    const left = first + PATIENCE - Date.now()
    setLate(left <= 0)
    if (left > 0 && left <= PATIENCE) lateTimer = setTimeout(look, left)
  }

  const go = () => {
    if (asking || !open.size) return
    if (urgent) {
      clearTimeout(timer)
      timer = setTimeout(round, 0)
    } else timer ??= setTimeout(round, Math.max(SETTLE, rested - Date.now()))
  }

  const ask = async (scope: string, wanted: ReadonlyMap<Doubter, string[]>): Promise<boolean> => {
    const inDoubt = [...wanted].flatMap(([who, all]) => {
      const doubts = open.get(who)
      return all.filter((key) => doubts?.get(key)?.since !== NEVER)
    })
    const keys = [...new Set([...inDoubt, ...[...wanted.values()].flat()])].slice(0, MAX_ASKED)
    const chosen = new Set(keys)
    const asked = [...wanted].map(([who, all]) => {
      const mine = all.filter((key) => chosen.has(key))
      const doubts = open.get(who)
      const checked = new Set(mine.filter((key) => doubts?.get(key)?.since === NEVER))
      for (const key of mine) doubts?.set(key, { since: doubts.get(key)?.since ?? Date.now(), asked: true })
      return { who, mine, checked, take: who.asked(mine) }
    })
    try {
      const page = await state.some(scope, keys)
      for (const { who, mine, checked, take } of asked) {
        const doubts = open.get(who)
        if (!doubts) continue
        // What did not fit the answer is still to be asked for.
        const sent = mine.filter((key) => page.next === null || byteOrder(key, page.next) <= 0)
        for (const key of sent) {
          const doubt = doubts.get(key)
          if (doubt?.asked) doubts.delete(key)
          else if (doubt?.checkAfter) doubts.set(key, { since: NEVER, asked: false })
        }
        take(page, sent, checked)
      }
      return true
    } catch (err) {
      for (const { who, mine } of asked) {
        const doubts = open.get(who)
        for (const key of mine) {
          const doubt = doubts?.get(key)
          if (doubt) doubt.asked = doubt.checkAfter = false
        }
        if (doubts) who.failed?.(readable(err))
      }
      return false
    }
  }

  const round = async () => {
    timer = undefined
    urgent = false
    // Reading begins again when the app can be seen and the engine is there: the channel says so.
    if (!iii.env.online || !iii.env.visible) return
    const calls = new Map<string, Map<Doubter, string[]>>()
    each((who, key, _, out) => {
      if (who.busy?.()) return
      if (out) {
        // Not in doubt while it was out, so it may be late already.
        return void out.then(() => {
          look()
          go()
        })
      }
      const scope = calls.get(who.scope()) ?? new Map<Doubter, string[]>()
      calls.set(who.scope(), scope)
      scope.set(who, [...(scope.get(who) ?? []), key])
    })
    if (!calls.size) return
    asking = true
    const began = Date.now()
    const answered = await Promise.all([...calls].map(([scope, wanted]) => ask(scope, wanted)))
    asking = false
    failures = answered.every(Boolean) ? 0 : failures + 1
    const took = Date.now() - began
    const pause = failures ? EVERY * 2 ** (failures - 1) : Math.max(EVERY * calls.size, SHARE * took)
    rested = Date.now() + Math.min(MAX_PAUSE, pause)
    for (const [who, keys] of open) if (!keys.size) open.delete(who)
    look()
    go()
  }

  const raise = (who: Doubter, key: string, since: number) => {
    const mine = open.get(who) ?? new Map<string, Doubt>()
    open.set(who, mine)
    const had = mine.get(key)
    if (!had) mine.set(key, { since, asked: false })
    else if (since === NEVER) {
      // In doubt until the read under way answers: it may fail.
      if (had.asked) mine.set(key, { since: had.since, asked: false, checkAfter: true })
    } else if (had.asked || had.checkAfter) mine.set(key, { since, asked: false })
    else had.since = Math.min(had.since, since)
  }

  return {
    doubt(who, key, now = false) {
      raise(who, key, Date.now())
      urgent ||= now
      lateTimer ??= setTimeout(look, PATIENCE)
      go()
    },
    check(who, key) {
      raise(who, key, NEVER)
      go()
    },
    settle(who, key) {
      if (open.get(who)?.delete(key) && late()) look()
    },
    forget(who) {
      open.delete(who)
      look()
    },
    go,
    late,
  }
}
