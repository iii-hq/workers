/** One key as it is now, and saving over it. */

import { createEffect, createSignal, on, onCleanup } from '@iii-dev/native-ui'
import { readable, state } from './api'
import type { StateEvent } from './feed'
import type { Size } from './format'
import { type Json, same, sizeOver } from './json'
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
  /** Shows a value at once (a switch just flipped); the store's word comes after it. */
  show(value: Json): void
  reload(): Promise<void>
}

/**
 * Changes made within a few milliseconds of each other are heard in any order.
 * Whether one begins where the last one ended: else there is more to hear, or
 * it came late, and only the store knows what it holds.
 */
const follows = (event: StateEvent, now: Held): boolean => {
  const was = event.before === undefined ? { status: 'gone' as const } : shown(event.before)
  return was.status === now.status && (was.status !== 'ready' || now.status !== 'ready' || same(was.value, now.value))
}
/** How long to wait for the rest of a burst before asking the store, in ms. */
export const SETTLE = 150

/** Follows one key: read each time changes begin to be heard, then kept by what is heard. null: none. */
export function useKey(channel: Channel, which: () => { scope: string; key: string } | null): KeyValue {
  const [held, setHeld] = createSignal<Held>({ status: 'loading' })
  /** Goes up with each change taken or shown: a read that began before it is old news. */
  let version = 0

  const reload = async () => {
    const at = which()
    if (!at) return
    const mine = ++version
    try {
      const next = heldOf(await state.read(at.scope, at.key))
      const now = held()
      if (mine !== version || (next.status === 'ready' && now.status === 'ready' && same(next.value, now.value))) return
      setHeld(next)
    } catch (err) {
      // What is on screen stays: it was true, and the page says it is not live.
      if (mine === version && held().status !== 'ready') setHeld({ status: 'failed', why: readable(err) })
    }
  }

  let timer: number | undefined
  let asking = false
  let again = false
  /** Asks the store, once the burst is over and no write of this app is out. */
  const doubt = () => {
    again = true
    if (timer !== undefined || asking) return
    timer = setTimeout(async () => {
      timer = undefined
      asking = true
      again = false
      const at = which()
      if (at) await tails.get(idOf(at.scope, at.key))
      await reload()
      asking = false
      if (again) doubt()
    }, SETTLE)
  }
  createEffect(
    on(which, () => {
      version++
      setHeld({ status: 'loading' })
    }),
  )
  createEffect(
    on([which, channel.epoch], ([at, epoch]) => {
      if (at && epoch) void reload()
    }),
  )
  onCleanup(
    channel.listen((event: StateEvent) => {
      const at = which()
      if (!at || event.scope !== at.scope || event.key !== at.key) return
      const next = follows(event, held())
      if (!next || asking) doubt()
      if (!next) return
      version++
      setHeld(event.after === undefined ? { status: 'gone' } : shown(event.after))
    }),
  )
  onCleanup(() => {
    version++
    again = false
    clearTimeout(timer)
  })
  return {
    held,
    show(value) {
      version++
      // Somebody may have written over it, and been heard already.
      doubt()
      setHeld({ status: 'ready', value })
    },
    reload,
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

/** The writes of one key go one after the other: a second tap must not overtake the first. */
const tails = new Map<string, Promise<unknown>>()
const idOf = (scope: string, key: string) => JSON.stringify([scope, key])

/** Saves `mine`, made from `base`, over whatever the key holds now. Never throws. */
export function save(scope: string, key: string, base: Json, mine: Json): Promise<Saved> {
  const id = idOf(scope, key)
  const job = (tails.get(id) ?? Promise.resolve()).then(async (): Promise<Saved> => {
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
  tails.set(id, job)
  void job.then(() => {
    if (tails.get(id) === job) tails.delete(id)
  })
  return job
}
