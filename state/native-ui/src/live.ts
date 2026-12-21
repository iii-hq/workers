/**
 * The state as the app hears it: one observer of every change for the pages,
 * the feed it fills, and the scopes. One VM per worker, so module state is
 * the app's. It listens only while a page is on screen and the engine is
 * connected, observes first and reads after.
 */

import { batch, createEffect, createSignal, iii, onCleanup } from '@iii-dev/native-ui'
import { observe, readable, state } from './api'
import { loadDevice } from './device'
import { createDoubts, type Doubts } from './doubts'
import { type Group, groupScopes, type Scope } from './families'
import { Feed, type StateEvent } from './feed'

/** Where a piece of the app hears of changes: the pages' one observer, or a widget's own. */
export interface Channel {
  /** Goes up each time changes begin to be heard: what was read before may be old. 0: not yet. */
  readonly epoch: () => number
  listen(heard: (event: StateEvent) => void): () => void
  /** The keys heard of here that have to be asked for. */
  readonly doubts: Doubts
}

// ── The pages' observer ─────────────────────────────────────────────────────

export const feed = new Feed(Date.now())

const [epoch, setEpoch] = createSignal(0)
const [live, setLive] = createSignal(false)
/** Changes a few times a second at most, while the feed or its counts do. */
const [beat, setBeat] = createSignal(0)

export { beat, live }

const listeners = new Set<(event: StateEvent) => void>()
const tell = (event: StateEvent) => {
  for (const heard of [...listeners]) {
    try {
      heard(event)
    } catch (err) {
      iii.reportError(err)
    }
  }
}

export const pages: Channel = {
  epoch,
  listen(heard) {
    listeners.add(heard)
    return () => listeners.delete(heard)
  },
  doubts: createDoubts(),
}

/** Every change is heard, and what is shown is what the store holds. */
export const sure = (): boolean => live() && !pages.doubts.late()

/** What a page says of itself while what it shows may be old; null while it is not, and before it first could be. */
export const stale = (): string | null => (!iii.env.online ? 'offline' : epoch() && !sure() ? 'not live' : null)

let beatTimer: number | undefined
export function beatSoon(): void {
  if (beatTimer !== undefined) return
  beatTimer = setTimeout(() => {
    beatTimer = undefined
    setBeat((n) => n + 1)
  }, 250)
}

let users = 0
let stop: (() => void) | undefined

function start(): () => void {
  let on = true
  const { off, ready } = observe({}, (event) => {
    feed.add(event, Date.now())
    if (event.type !== 'updated') scopesSoon()
    tell(event)
    beatSoon()
  })
  // The counts move with the clock too, down to none.
  let counted = false
  const clock = setInterval(() => {
    const some = feed.rate(Date.now()).writes > 0
    if (some || counted) beatSoon()
    counted = some
  }, 1000)
  void ready.then((heard) => {
    if (!on) return
    if (heard) feed.start(Date.now())
    setLive(heard)
    // Also when it cannot listen: then the app shows what it read, and says it is not live.
    setEpoch((n) => n + 1)
    void loadScopes()
  })
  return () => {
    on = false
    off()
    clearInterval(clock)
    feed.stop(Date.now())
    setLive(false)
    beatSoon()
  }
}

/** What every page begins with: the device's choices, and the pages' observer while the page is there and can be seen. */
export function useLive(): void {
  void loadDevice()
  createEffect(() => {
    if (!iii.env.visible || !iii.env.online) return
    if (users++ === 0) stop = start()
    onCleanup(() => {
      if (--users === 0) stop?.()
    })
  })
}

/**
 * An observer of one scope, or one key, for a widget: whatever else changes
 * never reaches it. An empty filter hears every change; null hears none.
 */
export function useChannel(only: () => { scope?: string; key?: string } | null): Channel {
  const [mine, setMine] = createSignal(0)
  const heard = new Set<(event: StateEvent) => void>()
  createEffect(() => {
    const what = only()
    if (!what || !iii.env.visible || !iii.env.online) return
    let on = true
    const { off, ready } = observe(what, (event) => {
      for (const hear of [...heard]) hear(event)
    })
    void ready.then(() => on && setMine((n) => n + 1))
    onCleanup(() => {
      on = false
      off()
    })
  })
  return {
    epoch: mine,
    listen(hear) {
      heard.add(hear)
      return () => heard.delete(hear)
    },
    doubts: createDoubts(),
  }
}

// ── The scopes ──────────────────────────────────────────────────────────────

const [scopes, setScopes] = createSignal<Scope[] | null>(null)
const [scopesError, setScopesError] = createSignal<string | null>(null)

/** The scopes as rows, the ones a machine names together. */
const [groups, setGroups] = createSignal<readonly Group[]>([])

export { groups, scopes, scopesError }

/** Scopes shown at most, the first by name: the search goes over them all. */
export const MAX_GROUPED = 20_000

let reads = 0
export async function loadScopes(): Promise<void> {
  const read = ++reads
  readAt = Date.now()
  try {
    const list = await state.scopes()
    const rows = await groupScopes(list.slice(0, MAX_GROUPED), () => new Promise((go) => setTimeout(go, 0)))
    if (read !== reads) return
    batch(() => {
      setScopes(list)
      setGroups(rows)
      setScopesError(null)
    })
    failures = 0
  } catch (err) {
    if (read !== reads) return
    setScopesError(readable(err))
    failures++
    scopesSoon()
  }
}

/** A key came or went: the counts are read again, at most every five seconds, and less often while they fail. */
const EVERY = 5000
const MAX_EVERY = 60_000
let readAt = 0
let failures = 0
let scopesTimer: number | undefined
function scopesSoon(): void {
  if (scopesTimer !== undefined) return
  scopesTimer = setTimeout(
    () => {
      scopesTimer = undefined
      if (users) void loadScopes()
    },
    Math.max(500, readAt + Math.min(MAX_EVERY, EVERY * 2 ** failures) - Date.now()),
  )
}
