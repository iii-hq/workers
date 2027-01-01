/**
 * What every widget does with the worker, once: follow `system::on-sample`
 * while the app is visible, read `system::history` once it follows (and
 * again when the series or the window change), read `system::snapshot`
 * when asked (and again every `refresh` seconds), roll the history forward
 * with each sample, and retry a failed read while samples keep coming. The
 * observables that scan (processes, workers, containers) are `useObserved`.
 */
import { type Accessor, createEffect, createMemo, createSignal, iii, onCleanup } from '@iii-dev/native-ui'
import {
  type History,
  latest,
  type Points,
  roll,
  type Sample,
  type Snapshot,
  sum,
  type Volume,
  type WindowName,
  why,
} from './data'

export interface FeedOptions {
  /** The series to read; null: not yet (they depend on the snapshot). Omitted: no history. */
  series?: (feed: Feed) => readonly string[] | null
  /** The history's window (default 15 minutes). */
  window?: () => WindowName
  /** Read the snapshot too (a function: only while it says so). */
  snapshot?: boolean | ((feed: Feed) => boolean)
  /** Read the snapshot again every this many seconds while following. */
  refresh?: number
  /** Follow `system::on-sample` (default true); without it, only the reads. */
  samples?: boolean
}

export interface Feed {
  history: Accessor<History | null>
  /** The newest sample's values. */
  values: Accessor<Record<string, number>>
  /** The newest sample's time (0 before one). */
  at: Accessor<number>
  snapshot: Accessor<Snapshot | null>
  /** The newest sample's volumes, else the snapshot's. */
  volumes: Accessor<Volume[]>
  /** The last read that failed, until one succeeds. */
  error: Accessor<string>
  /** A key's newest number: the sample's, else the history's. */
  now(key: string): number | null
  /** A key's history (summed when several), [] before it is read. */
  points(...keys: string[]): Points
  /** Whether the history or a sample carries the key (true before the history is read). */
  reports(key: string): boolean
  /** Anything to draw yet: a sample, a history or a snapshot. */
  any(): boolean
}

const SAMPLE = 'system::on-sample'
/** Samples between two retries of a failed read. */
const RETRY_EVERY = 5

export function useMachine(o: FeedOptions = {}): Feed {
  const [history, setHistory] = createSignal<History | null>(null)
  const [values, setValues] = createSignal<Record<string, number>>({})
  const [volumes, setVolumes] = createSignal<Volume[] | null>(null)
  const [at, setAt] = createSignal(0)
  const [snapshot, setSnapshot] = createSignal<Snapshot | null>(null)
  const [following, setFollowing] = createSignal(false)
  const [error, setError] = createSignal('')
  // Samples averaged into the newest point so far.
  let open = 1
  // Bumped on each read, so an older answer never overwrites a newer one.
  let generation = 0
  let snapshotGeneration = 0
  let historyFailed = false
  let snapshotFailed = false
  let sinceRetry = 0

  // One string, so the history is read again only when the list changes
  // (set below, once the feed exists for `series` to look at).
  let keys: Accessor<string | null> = () => null
  const windowName = () => o.window?.() ?? '15m'

  const readHistory = () => {
    const k = keys()
    if (!k) return
    const mine = ++generation
    iii.call<History>('system::history', { series: k.split(','), window: windowName() }, { timeoutMs: 10_000 }).then(
      (h) => {
        if (mine !== generation) return
        open = 1
        historyFailed = false
        setHistory(h && typeof h === 'object' && h.series && typeof h.series === 'object' ? h : null)
        setError('')
      },
      (e: unknown) => {
        if (mine !== generation) return
        historyFailed = true
        setError(`Couldn't read the history: ${why(e)}`)
      },
    )
  }

  const readSnapshot = () => {
    const mine = ++snapshotGeneration
    iii.call<Snapshot>('system::snapshot', {}, { timeoutMs: 10_000 }).then(
      (s) => {
        if (mine !== snapshotGeneration) return
        snapshotFailed = false
        if (s && typeof s === 'object' && s.host && s.cpu) setSnapshot(s)
        setError('')
      },
      (e: unknown) => {
        if (mine !== snapshotGeneration) return
        snapshotFailed = true
        setError(`Couldn't read the machine: ${why(e)}`)
      },
    )
  }

  const onSample = (sample: Sample) => {
    if (!sample || typeof sample.at !== 'number' || !sample.values || typeof sample.values !== 'object') return
    setValues(sample.values)
    if (Array.isArray(sample.volumes)) setVolumes(sample.volumes)
    setAt(sample.at)
    const h = history()
    if (h) {
      const next = roll(h, sample, open)
      open = next.open
      if (next.history !== h) setHistory(next.history)
    }
    // A read that failed is tried again while the worker keeps answering.
    if (historyFailed || snapshotFailed) {
      if (sinceRetry++ % RETRY_EVERY === 0) {
        if (historyFailed) readHistory()
        if (snapshotFailed) readSnapshot()
      }
    } else sinceRetry = 0
  }

  const feed: Feed = {
    history,
    values,
    at,
    snapshot,
    volumes: () => volumes() ?? snapshot()?.volumes ?? [],
    error,
    now: (key) => {
      const v = values()[key]
      return typeof v === 'number' && Number.isFinite(v) ? v : latest(history()?.series[key])
    },
    points: (...ks) => {
      const h = history()
      if (!h) return []
      if (ks.length === 1) return h.series[ks[0]] ?? []
      return ks.reduce<Points>((acc, k) => sum(acc, h.series[k] ?? []), [])
    },
    reports: (key) => {
      const h = history()
      return !h || key in h.series || typeof values()[key] === 'number'
    },
    any: () => history() !== null || snapshot() !== null || Object.keys(values()).length > 0,
  }
  keys = createMemo(() => (o.series ? (o.series(feed)?.join(',') ?? null) : null))

  // Follow while the app is visible; read once the observer is active, so
  // no sample falls between the read and the first event.
  createEffect(() => {
    if (!iii.env.visible) return
    let live = true
    onCleanup(() => {
      live = false
      setFollowing(false)
    })
    if (o.samples === false) {
      setFollowing(true)
      return
    }
    const sub = iii.on<Sample>(SAMPLE, {}, onSample)
    onCleanup(sub)
    void sub.ready.then(
      () => live && setFollowing(true),
      (e: unknown) => live && setError(`Couldn't follow the machine: ${why(e)}`),
    )
  })

  createEffect(() => {
    if (!following() || keys() === null) return
    windowName()
    readHistory()
  })

  createEffect(() => {
    if (!following() || !(typeof o.snapshot === 'function' ? o.snapshot(feed) : o.snapshot)) return
    readSnapshot()
    if (o.refresh) {
      const timer = setInterval(readSnapshot, o.refresh * 1000)
      onCleanup(() => clearInterval(timer))
    }
    // With no samples to retry on, a failed read is tried again every 15 s.
    if (o.samples === false) {
      const retry = setInterval(() => snapshotFailed && readSnapshot(), 15_000)
      onCleanup(() => clearInterval(retry))
    }
  })

  return feed
}

/**
 * Follows an observable that scans (`system::on-processes`, …) while the
 * app is visible: its newest event, checked by `accept`, and the error of a
 * subscription that failed.
 */
export function useObserved<T>(
  fn: string,
  accept: (payload: unknown) => T | null,
): { data: Accessor<T | null>; error: Accessor<string> } {
  const [data, setData] = createSignal<T | null>(null)
  const [error, setError] = createSignal('')
  createEffect(() => {
    if (!iii.env.visible) return
    let live = true
    const sub = iii.on<unknown>(fn, {}, (payload) => {
      const v = accept(payload)
      if (v !== null) {
        setData(() => v)
        setError('')
      }
    })
    onCleanup(() => {
      live = false
      sub()
    })
    void sub.ready.then(
      () => undefined,
      (e: unknown) => live && setError(`Couldn't follow the machine: ${why(e)}`),
    )
  })
  return { data, error }
}
