/** One key as it is now, and saving over it. */

import { batch, createEffect, createMemo, createSignal, on, onCleanup, untrack } from '@iii-dev/native-ui'
import { readable, state } from './api'
import { type Doubter, inTurn } from './doubts'
import { precedes } from './feed'
import type { Size } from './format'
import { isOver, type Json, same, sizeOver } from './json'
import type { Channel } from './live'
import { type Conflict, type Outcome, planSave, readSave } from './save'
import type { Entry } from './shape'

export type Held =
  | { status: 'loading' }
  | { status: 'ready'; value: Json }
  /** Too large for this app, or for the worker to send. */
  | { status: 'large'; size: Size }
  | { status: 'gone' }
  | { status: 'failed'; why: string }

/**
 * Past so much text, or so many fields, a value is not shown: going over it a
 * few times in a save would pass the time of a step. A value of more than
 * `MAX_FIELDS` is shown as JSON and not edited, which goes over it at each key
 * typed; a switch of it is written all the same.
 */
const MAX_SHOWN = 500_000
const MAX_SHOWN_FIELDS = 10_000
export const MAX_FIELDS = 3000

/** How the page of a key shows a value: as it is, as JSON to read only, or not at all (then its size). */
export function onItsPage(value: Json): 'value' | 'json' | Size {
  return (
    sizeOver(value, MAX_SHOWN, MAX_SHOWN_FIELDS) ??
    (isOver(value, Number.POSITIVE_INFINITY, MAX_FIELDS) ? 'json' : 'value')
  )
}

const shown = (value: Json): Held => {
  const size = sizeOver(value, MAX_SHOWN, MAX_SHOWN_FIELDS)
  return size ? { status: 'large', size } : { status: 'ready', value }
}

const heldOf = (entry: Entry | null): Held =>
  !entry
    ? { status: 'gone' }
    : entry.omitted !== undefined
      ? { status: 'large', size: entry.omitted }
      : shown(entry.value)

export interface KeyValue {
  held: () => Held
  /** The place of the change that left what is held; null when it was read, or written here and not told yet. */
  place: () => number | null
  /** Shows what this app writes, or wrote, until the store tells. */
  show(value: Json): void
  /** What the store is known to hold, read again now. */
  reload(): void
}

const heldAfter = (value: Json | undefined): Held => (value === undefined ? { status: 'gone' } : shown(value))
const sameHeld = (a: Held, b: Held): boolean =>
  a.status === b.status && (a.status !== 'ready' || b.status !== 'ready' || same(a.value, b.value))

interface Known {
  held: Held
  /** Every change of the key up to this place is in it; null: the worker does not say. */
  order: number | null
  /** The place of the change that left it, when that one was heard. */
  from: number | null
}
/** A key is quiet when nothing more is heard of it for this, in ms; twice as long after each check that found it right. */
const QUIET = 1000
const MAX_QUIET = 30_000
const NOTHING: Known = { held: { status: 'loading' }, order: -1, from: null }

/**
 * Follows one key: read each time changes begin to be heard, then kept by what
 * is heard. Changes made together are heard in any order, so the last one by
 * its place wins. Without places, a change is shown when it begins where the
 * last one ended, and the store is asked once they stop; else there is more to
 * hear, or it came late, and the store is asked. A change older by its place
 * that begins where the key is says the places went back (a store's clock, a
 * failover): the store is asked, and places are not believed until it answers.
 * null: follows none.
 */
export function useKey(channel: Channel, which: () => { scope: string; key: string } | null): KeyValue {
  const at = createMemo(which, null, { equals: (a, b) => a?.scope === b?.scope && a?.key === b?.key })
  const [known, setKnown] = createSignal(NOTHING)
  const [mine, setMine] = createSignal<Json | undefined>(undefined)
  const held = createMemo((): Held => {
    const value = mine()
    return value === undefined ? known().held : shown(value)
  })
  /** Goes up with each change heard, and each value shown. */
  let heard = 0
  let wrote = 0
  /**
   * Goes up with each key and each time changes begin to be heard again; a
   * read of an earlier one does not count as an answer.
   */
  let hearing = 0
  /**
   * A read asked while hearing has answered. Until one has, changes heard say
   * nothing of those made before: however new they are, the store is read.
   */
  let answered = false
  /**
   * The last changes taken as heard late (older by their place, and not going
   * on from what was known), with when they were heard. One that goes on from
   * what is known later came after it: the places went back.
   */
  let late: { heard: number; before: Held; after: Held }[] = []
  const wentBack = () => {
    const now = known().held
    return late.some((change) => sameHeld(change.before, now) && !sameHeld(change.before, change.after))
  }

  /**
   * A change taken without its place may have come late, to a value that is
   * again what it began from. The next change tells, as it goes on from here or
   * not: only after the last one is there the store to ask.
   */
  let check: number | undefined
  let quiet = QUIET
  const checkOnceQuiet = () => {
    clearTimeout(check)
    check = setTimeout(() => {
      quiet = Math.min(MAX_QUIET, 2 * quiet)
      const key = at()?.key
      if (key !== undefined) channel.doubts.check(who, key)
    }, quiet)
  }

  const know = (held: Held, order: number | null, from: number | null) => {
    const now = known()
    const still = sameHeld(held, now.held)
    setKnown({ held: still ? now.held : held, order, from: from ?? (still ? now.from : null) })
  }
  /** Nothing of it is on screen yet: what the store said a moment ago is better. */
  const blank = () => ['loading', 'failed'].includes(known().held.status)
  const who: Doubter = {
    scope: () => at()?.scope ?? '',
    asked() {
      const [heardThen, wroteThen, hearingThen] = [heard, wrote, hearing]
      // What was heard until now is in the answer.
      clearTimeout(check)
      return (page, [key], checked) => {
        if (key === undefined || key !== at()?.key) return
        if (hearing === hearingThen) answered = true
        batch(() => {
          // The write was over before the store was asked: what the page says, or a change heard after it, speaks.
          const over = wrote === wroteThen
          const { order } = known()
          const older = page.order === null || order === null ? null : page.order < order
          // With nothing heard since, what it says is the newest, also by a clock set back.
          if (heard !== heardThen && older !== false) {
            if (older) return void (over && setMine(undefined))
            // Not known to be newer than what was heard: asked again, and what is on screen stays.
            again(key, checked.has(key))
            if (!blank()) return
          }
          if (over) setMine(undefined)
          const says = heldOf(page.entries.find((entry) => entry.key === key) ?? null)
          if (!sameHeld(says, known().held)) quiet = QUIET
          know(says, page.order, null)
          // Those heard before it was asked are in it.
          late = late.filter((change) => change.heard > heardThen)
          if (wentBack()) distrust()
        })
      }
    },
    failed(why) {
      // What is on screen stays: it was true, and the page says it is not live.
      if (blank()) setKnown({ ...NOTHING, held: { status: 'failed', why } })
    },
  }
  const doubt = (now = false) => {
    quiet = QUIET
    const key = at()?.key
    if (key !== undefined) channel.doubts.doubt(who, key, now)
  }
  /** Asked again as it was: a change heard since puts no doubt on a key that was only checked. */
  const again = (key: string, checked: boolean) => {
    if (!checked) return doubt()
    quiet = QUIET
    channel.doubts.check(who, key)
  }
  /** The places went back: the store is asked, and places are not believed until it answers. */
  const distrust = () => {
    late = []
    know(known().held, null, null)
    doubt()
  }
  createEffect(
    on(at, () => {
      late = []
      batch(() => {
        setKnown(NOTHING)
        setMine(undefined)
      })
      onCleanup(() => {
        clearTimeout(check)
        channel.doubts.forget(who)
      })
    }),
  )
  createEffect(
    on([at, channel.epoch], ([now, epoch]) => {
      hearing++
      answered = false
      if (now && epoch) doubt(true)
    }),
  )
  onCleanup(
    channel.listen((event) => {
      const now = at()
      if (!now || event.scope !== now.scope || event.key !== now.key) return
      heard++
      const { held: before, order } = known()
      const newer = event.order === null || order === null ? null : event.order > order
      const begins = sameHeld(heldAfter(event.before), before)
      const takes = newer ?? begins
      batch(() => {
        if (newer === false && begins && !sameHeld(heldAfter(event.before), heldAfter(event.after))) {
          // Older by its place, yet it goes on from what is known: the places went back, or the value came back to what it was.
          return distrust()
        }
        // What was written here is in the store, and what is known is as new: from now on that speaks.
        if ((takes || newer !== null) && event.after !== undefined && same(event.after, mine())) setMine(undefined)
        if (takes) {
          know(heldAfter(event.after), event.order, event.order)
          // One taken as late goes on from this one.
          if (wentBack()) return distrust()
          if (newer === null) return checkOnceQuiet()
        } else if (event.order === null || order === null || !precedes(event.order, order)) return doubt()
        else late = [...late.slice(-7), { heard, before: heldAfter(event.before), after: heldAfter(event.after) }]
        // Newer than what a read said, not only than other changes heard: until a read answers, the store is asked.
        if (newer && answered && mine() === undefined) channel.doubts.settle(who, now.key)
      })
    }),
  )
  return {
    held,
    place: () => (mine() === undefined ? known().from : null),
    show(value) {
      const now = untrack(held)
      if (now.status === 'ready' && same(now.value, value)) return
      wrote++
      setMine(() => value)
      doubt()
    },
    reload() {
      setMine(undefined)
      doubt(true)
    },
  }
}

/** `value`: what the key holds now. */
export type Saved =
  | Outcome
  | { kind: 'nothing'; value: Json }
  | { kind: 'conflict'; conflicts: Conflict[]; value: Json }
  | { kind: 'refused'; why: string }
  | { kind: 'failed'; why: string }

/** Comparing a wide value takes a part of a step: what comes after it begins another. */
const pause = () => new Promise<void>((go) => setTimeout(go, 0))

/** Saves `mine`, made from `base`, over whatever the key holds now. Never throws. */
export function save(scope: string, key: string, base: Json, mine: Json): Promise<Saved> {
  return inTurn(scope, key, async (): Promise<Saved> => {
    try {
      const entry = await state.read(scope, key)
      if (entry && heldOf(entry).status === 'large')
        return { kind: 'refused', why: 'It is now too large to change here.' }
      await pause()
      const plan = planSave(base, mine, entry?.value)
      const value = entry?.value ?? null
      if (plan.kind === 'conflict' || plan.kind === 'nothing') return { ...plan, value }
      if (plan.kind !== 'write') return plan
      const written = await state.update(scope, key, plan.ops)
      await pause()
      return readSave(plan, written)
    } catch (err) {
      return { kind: 'failed', why: readable(err) }
    }
  })
}
