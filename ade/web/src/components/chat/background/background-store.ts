import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useSyncExternalStore,
} from 'react'
import { errText, isFunctionNotFound } from '@/lib/errors'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import {
  appendEvents,
  type BackgroundFunctions,
  type BackgroundItem,
  type BackgroundNotice,
  backgroundFunctions,
  isEnded,
  isLive,
  type MonitorEvent,
  mergeListed,
  mergeNotice,
  parseBackgroundListAnswer,
  parseBackgroundNotice,
  parseMonitorRead,
  parseShellRead,
  type ShellRead,
  stopReason,
  upsertItem,
} from './background-items'

/** `iii::`, so the delivery spans read as internal and stay out of Traces. */
export const BACKGROUND_HANDLER = 'iii::console::harness_background'

export type BackgroundClient = Pick<
  IiiClient,
  'browserId' | 'call' | 'on' | 'observe' | 'addConnectionStateListener'
>

/**
 * How long after a stop the tray lists again if nothing ended it: the harness
 * gives a stop nothing answered back as `running` after 120 s, and a lost
 * notice must not leave "Stopping…" on screen.
 */
export const STOP_CHECK_MS = 125_000
/** A failing `list` is tried this many times, then waits for a reconnect. */
export const LIST_TRIES = 6
/** Failed reads and lists try again after 1 s, 2 s, 4 s… up to this. */
export const RETRY_MAX_MS = 30_000
/** An ended monitor's events are tried this many times (the worker may have lost them). */
const ENDED_READ_TRIES = 3
/** A clock sample that moves the offset less than this is not news. */
const SKEW_SLACK_MS = 500
/** One read's `more` is followed this many times before the next notice. */
const READ_PAGES = 20

export interface BackgroundSnapshot {
  /** The conversation's harness follows its background work. */
  available: boolean
  /** Every item this tab knows, the old ones too (for the chips), oldest first. */
  items: readonly BackgroundItem[]
  byToolCallId: ReadonlyMap<string, BackgroundItem>
  /** The calls whose item still runs; the same set while that does not change. */
  liveCallIds: ReadonlySet<string>
  /** A monitor's events so far (the last 500). */
  events: Readonly<Record<string, readonly MonitorEvent[]>>
  /** Why the last stop of an item failed, until it is asked again. */
  stopErrors: Readonly<Record<string, string>>
  /** The item whose output or feed is open. */
  viewing: string | null
  /** The worker's clock minus this tab's (its `now_ms`); 0 until one is read. */
  skewMs: number
  /** Counts reconnects: an open shell view reads on from its `next`. */
  epoch: number
}

export interface BackgroundStoreOptions {
  /**
   * A sub-agent's transcript: `sessionId` is the sub-agent's session, and
   * its notices are the ones whose `transcript_session_id` it is (their
   * `session_id` is the conversation's).
   */
  transcript?: boolean
  getClient?: () => Promise<BackgroundClient>
  /** The tab's clock (tests). */
  now?: () => number
}

const NO_EVENTS: readonly MonitorEvent[] = []
const NO_CALLS: ReadonlySet<string> = new Set()
const NO_MAP: ReadonlyMap<string, BackgroundItem> = new Map()

const EMPTY: BackgroundSnapshot = {
  available: false,
  items: [],
  byToolCallId: NO_MAP,
  liveCallIds: NO_CALLS,
  events: {},
  stopErrors: {},
  viewing: null,
  skewMs: 0,
  epoch: 0,
}

/** A monitor's read state. */
interface MonitorSync {
  /** Read once: every event through `synced` is held. */
  read: boolean
  synced: number
  /** The newest seq a notice said there is. */
  seen: number
  reading: boolean
  /** The newest seq a notice brought while a read was out. */
  during: number
  failures: number
}

function backoff(failures: number): number {
  return Math.min(RETRY_MAX_MS, 1000 * 2 ** Math.max(0, failures - 1))
}

function sameSet(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
  if (a.size !== b.size) return false
  for (const value of a) if (!b.has(value)) return false
  return true
}

function without<T>(record: Readonly<Record<string, T>>, key: string) {
  if (!(key in record)) return record
  const next = { ...record }
  delete next[key]
  return next
}

/**
 * The background shells and monitors of one conversation, live, outside
 * React's tree: `list` once (with `all`, so a chip on an old call still reads
 * its outcome), every `on-changed` notice for the session, and `list` again
 * after a reconnect. Components read it through `useSyncExternalStore`, each
 * the slice it draws (the tray all of it, a chip its own item), so a notice
 * redraws what it changed, never the transcript.
 */
/** When a change of an item happened: its `rev`, and the worker's clock. */
interface Stamp {
  rev?: number
  nowMs?: number
}

/**
 * Whether a change stamped `stamp` comes before the one already applied: a
 * `rev` not above the applied one (two changes may share a millisecond);
 * with no `rev` on either side, a `now_ms` below it. Unknown: not before.
 */
function comesBefore(stamp: Stamp, applied: Stamp | undefined): boolean {
  if (!applied) return false
  if (stamp.rev !== undefined && applied.rev !== undefined)
    return stamp.rev <= applied.rev
  if (stamp.nowMs !== undefined && applied.nowMs !== undefined)
    return stamp.nowMs < applied.nowMs
  return false
}

export class BackgroundStore {
  readonly sessionId: string
  /** The harness that runs the conversation and reports its items (H26). */
  readonly harness: string
  /** Its `<harness>::background::*` functions. */
  readonly functions: BackgroundFunctions
  /** Follows a sub-agent's transcript (see `BackgroundStoreOptions`). */
  readonly transcript: boolean
  private snapshot: BackgroundSnapshot = EMPTY
  private readonly listeners = new Set<() => void>()
  private readonly getClient: () => Promise<BackgroundClient>
  private readonly clock: () => number
  private client: BackgroundClient | null = null
  private running = false
  private generation = 0
  private cleanups: Array<() => void> = []
  private timers = new Set<ReturnType<typeof setTimeout>>()
  /** Ids a notice changed since the pending `list` was asked for. */
  private noticedSince: Set<string> | null = null
  /**
   * Per item, the stamp of the newest notice or `list` applied to it: its
   * `rev`, and the worker's clock (`now_ms`) for a worker with no `rev`. The
   * engine does not keep notices in order, so one that comes before it
   * cannot change the item's state (W2-P23).
   */
  private readonly applied = new Map<string, Stamp>()
  private readonly monitors = new Map<string, MonitorSync>()
  /** Stops whose call is still out. */
  private readonly stopsOut = new Set<string>()
  /**
   * Stops this tab asked for: "Stopping…" holds against a `list` that says
   * running until a `state` notice with another state, the stop's refusal,
   * a `list` that tells its outcome, or the check two minutes on.
   */
  private readonly stopHolds = new Set<string>()
  /**
   * Per held stop the worker took (its call answered), `listsAsked` then: a
   * `list` asked after it saw the item `stopping` or what came of it.
   */
  private readonly stopsTaken = new Map<string, number>()
  /** `list` calls asked so far. */
  private listsAsked = 0
  /** The `list` in flight (one at a time), and whether another was asked for. */
  private listing: Promise<void> | null = null
  private listAgain = false
  private listFailures = 0

  constructor(
    sessionId: string,
    harness: string,
    options: BackgroundStoreOptions = {},
  ) {
    this.sessionId = sessionId
    this.harness = harness
    this.functions = backgroundFunctions(harness)
    this.transcript = options.transcript === true
    this.getClient = options.getClient ?? getIiiClient
    this.clock = options.now ?? Date.now
  }

  /* ── React's side ─────────────────────────────────────────────────── */

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  getSnapshot = (): BackgroundSnapshot => this.snapshot

  /** The worker's clock, as near as this tab can tell. */
  now = (): number => this.clock() + this.snapshot.skewMs

  /** Stories and tests: what the store holds, with no engine behind it. */
  seed(
    patch: Partial<
      Pick<
        BackgroundSnapshot,
        'items' | 'events' | 'stopErrors' | 'available' | 'skewMs'
      >
    >,
  ): void {
    this.set({ available: true, ...patch })
  }

  openView = (id: string): void => this.set({ viewing: id })

  closeView = (): void => this.set({ viewing: null })

  private set(patch: Partial<BackgroundSnapshot>): void {
    const prev = this.snapshot
    const next: BackgroundSnapshot = { ...prev, ...patch }
    if (patch.items && patch.items !== prev.items) {
      const byToolCallId = new Map<string, BackgroundItem>()
      const live = new Set<string>()
      for (const item of patch.items) {
        byToolCallId.set(item.toolCallId, item)
        if (isLive(item)) live.add(item.toolCallId)
      }
      next.byToolCallId = byToolCallId
      next.liveCallIds = sameSet(live, prev.liveCallIds)
        ? prev.liveCallIds
        : live
    }
    this.snapshot = next
    for (const listener of [...this.listeners]) listener()
  }

  private item(id: string): BackgroundItem | undefined {
    return this.snapshot.items.find((item) => item.id === id)
  }

  /* ── the life of the store ────────────────────────────────────────── */

  /** Connects: observe first, so nothing added before the first list is lost. */
  start(): void {
    if (this.running) return
    this.running = true
    const generation = ++this.generation
    const alive = () => this.running && this.generation === generation
    void (async () => {
      let client: BackgroundClient
      try {
        client = await this.getClient()
      } catch {
        return
      }
      if (!alive()) return
      this.client = client
      const off = client.on(BACKGROUND_HANDLER, (payload: unknown) => {
        const notice = parseBackgroundNotice(payload)
        // The handler is shared by every conversation this tab observes.
        if (notice && this.owns(notice) && alive()) this.onNotice(notice)
      })
      this.cleanups.push(off)
      const offObserver = client.observe(
        {
          function_id: this.functions.onChanged,
          filters: {
            [this.transcript
              ? 'input.transcript_session_id'
              : 'input.session_id']: { $eq: this.sessionId },
          },
        },
        `${BACKGROUND_HANDLER}::${client.browserId}`,
      )
      this.cleanups.push(() => {
        try {
          offObserver()
        } catch {
          // The SDK is already disposed.
        }
      })
      let wasConnected = true
      this.cleanups.push(
        client.addConnectionStateListener((connection) => {
          if (connection === 'connected' && !wasConnected && alive())
            this.reconnected()
          wasConnected = connection === 'connected'
        }),
      )
      this.set({ available: true })
      await this.list()
    })()
  }

  /** A notice about this conversation's items, or this sub-agent's. */
  private owns(notice: BackgroundNotice): boolean {
    return this.transcript
      ? notice.item.transcriptSessionId === this.sessionId
      : notice.sessionId === this.sessionId
  }

  /** Disconnects; what it holds stays, so a restart (StrictMode) picks it up. */
  dispose(): void {
    this.running = false
    this.client = null
    for (const cleanup of this.cleanups.splice(0)) cleanup()
    for (const timer of this.timers) clearTimeout(timer)
    this.timers.clear()
    // Their checks were timers; a restart lists afresh.
    this.stopHolds.clear()
    this.stopsTaken.clear()
    for (const sync of this.monitors.values()) sync.reading = false
  }

  private releaseStop(id: string): void {
    this.stopHolds.delete(id)
    this.stopsTaken.delete(id)
  }

  private later(ms: number, fn: () => void): void {
    if (!this.running) return
    const timer = setTimeout(() => {
      this.timers.delete(timer)
      if (this.running) fn()
    }, ms)
    this.timers.add(timer)
  }

  /** Back after a drop: what changed meanwhile, and what each feed missed. */
  private reconnected(): void {
    this.listFailures = 0
    this.set({ epoch: this.snapshot.epoch + 1 })
    void this.list().then(() => {
      for (const item of this.snapshot.items)
        if (item.kind === 'monitor') this.readMonitor(item.id)
    })
  }

  /* ── the clock ────────────────────────────────────────────────────── */

  private sampleClock(nowMs: number | undefined): void {
    if (nowMs === undefined) return
    const skewMs = nowMs - this.clock()
    if (Math.abs(skewMs - this.snapshot.skewMs) >= SKEW_SLACK_MS)
      this.set({ skewMs })
  }

  /* ── list and notices ─────────────────────────────────────────────── */

  /**
   * Lists the conversation's items. One `list` at a time: asked for while one
   * is out, it runs once more after it, so an answer from before a reconnect
   * never lands after a newer one.
   */
  private list(): Promise<void> {
    if (this.listing) {
      this.listAgain = true
      return this.listing
    }
    const run = async () => {
      try {
        do {
          this.listAgain = false
          if (!(await this.listOnce())) break
        } while (this.listAgain && this.running)
      } finally {
        this.listing = null
      }
    }
    this.listing = run()
    return this.listing
  }

  /** One `list` call; false when it failed. */
  private async listOnce(): Promise<boolean> {
    const client = this.client
    if (!client) return false
    const order = ++this.listsAsked
    const asked = new Set<string>()
    this.noticedSince = asked
    let answer: ReturnType<typeof parseBackgroundListAnswer>
    try {
      answer = parseBackgroundListAnswer(
        await client.call(this.functions.list, {
          session_id: this.sessionId,
          all: true,
        }),
      )
    } catch (err) {
      if (isFunctionNotFound(err)) {
        // The harness's functions are not there (removed, or not up yet): no
        // tray and no chips until a reconnect or a refresh lists again.
        this.set({ available: false, items: [] })
        return false
      }
      // Tried `LIST_TRIES` times, it waits for a reconnect.
      this.listFailures += 1
      if (this.listFailures < LIST_TRIES)
        this.later(backoff(this.listFailures), () => void this.list())
      return false
    } finally {
      if (this.noticedSince === asked) this.noticedSince = null
    }
    if (!this.running) return false
    this.listFailures = 0
    this.sampleClock(answer.nowMs)
    // A listed item stands unless what was applied comes after it: a higher
    // `rev`; with no `rev`, a notice that came while the list was out and is
    // newer than the list by the worker's clock (with no clock, any such
    // notice). The items it sets then count from the list's stamp.
    const listedAt = answer.nowMs
    const kept = new Set<string>()
    for (const item of answer.items) {
      const last = this.applied.get(item.id)
      const newer =
        last?.rev !== undefined && item.rev !== undefined
          ? last.rev > item.rev
          : asked.has(item.id) &&
            (listedAt === undefined ||
              (last?.nowMs ?? Number.NEGATIVE_INFINITY) > listedAt)
      if (newer) kept.add(item.id)
      else this.applied.set(item.id, { rev: item.rev, nowMs: listedAt })
    }
    let items = mergeListed(this.snapshot.items, answer.items, kept)
    // A stop this tab asked for keeps its "Stopping…" over a list that
    // still says running (answered before the worker took it); an ending
    // ends the hold, and so does a list asked after the worker took it that
    // has the item running with a stop error: the stop failed (the worker
    // clears the error when it takes a stop, so it is this stop's).
    for (const id of this.stopHolds) {
      const item = items.find((i) => i.id === id)
      const taken = this.stopsTaken.get(id)
      if (item && isEnded(item)) this.releaseStop(id)
      else if (
        item?.state === 'running' &&
        !kept.has(id) &&
        answer.stopErrors[id] !== undefined &&
        taken !== undefined &&
        order > taken
      )
        this.releaseStop(id)
      else if (item?.state === 'running')
        items = upsertItem(items, { ...item, state: 'stopping' })
    }
    let stopErrors = this.snapshot.stopErrors
    // The harness keeps a failed stop's error on the item until its state
    // changes: `list` says which items have one.
    for (const item of answer.items) {
      if (kept.has(item.id) || this.stopHolds.has(item.id)) continue
      const stopError = answer.stopErrors[item.id]
      stopErrors = stopError
        ? { ...stopErrors, [item.id]: stopError }
        : without(stopErrors, item.id)
    }
    this.set({ items, stopErrors, available: true })
    for (const item of answer.items) {
      if (item.kind !== 'monitor') continue
      const sync = this.monitorSync(item.id)
      // Its count says events came that this tab has not read.
      if (!sync.read || sync.synced < (item.eventCount ?? 0))
        this.readMonitor(item.id)
    }
    return true
  }

  private onNotice(notice: BackgroundNotice): void {
    const { item: incoming } = notice
    this.sampleClock(notice.nowMs)
    const current = this.item(incoming.id)
    const stamp: Stamp = { rev: incoming.rev, nowMs: notice.nowMs }
    const stale =
      current !== undefined && comesBefore(stamp, this.applied.get(incoming.id))
    if (!stale) {
      this.noticedSince?.add(incoming.id)
      this.applied.set(incoming.id, stamp)
      // The stop's outcome: running again (with its error) or ended.
      if (notice.change === 'state' && incoming.state !== 'stopping')
        this.releaseStop(incoming.id)
    }
    const merged = mergeNotice(current, notice, stale)
    const patch: Partial<BackgroundSnapshot> = {}
    if (merged !== current)
      patch.items = upsertItem(this.snapshot.items, merged)
    // The item carries its stop's error until its state changes (a past
    // notice's error, or its absence, is past too).
    if (!stale && notice.stopError)
      patch.stopErrors = {
        ...this.snapshot.stopErrors,
        [incoming.id]: notice.stopError,
      }
    else if (
      !stale &&
      notice.change === 'state' &&
      incoming.id in this.snapshot.stopErrors
    )
      patch.stopErrors = without(this.snapshot.stopErrors, incoming.id)
    if (merged.kind === 'monitor' && notice.events) {
      patch.events = {
        ...this.snapshot.events,
        [merged.id]: appendEvents(
          this.snapshot.events[merged.id] ?? NO_EVENTS,
          notice.events,
        ),
      }
    }
    if (Object.keys(patch).length > 0) this.set(patch)
    if (merged.kind !== 'monitor') return
    const sync = this.monitorSync(merged.id)
    const newest = Math.max(notice.next ?? 0, notice.events?.at(-1)?.seq ?? 0)
    sync.seen = Math.max(sync.seen, newest)
    if (sync.reading) sync.during = Math.max(sync.during, newest)
    this.advance(merged.id, sync)
    // The first sight of a monitor reads its feed; a gap (a notice missed,
    // a burst cut to 20) reads what is missing. One read at a time.
    if (!sync.read || sync.synced < sync.seen) this.readMonitor(merged.id)
  }

  /* ── a monitor's feed ─────────────────────────────────────────────── */

  private monitorSync(id: string): MonitorSync {
    let sync = this.monitors.get(id)
    if (!sync) {
      sync = {
        read: false,
        synced: 0,
        seen: 0,
        reading: false,
        during: 0,
        failures: 0,
      }
      this.monitors.set(id, sync)
    }
    return sync
  }

  /** Moves `synced` over the events held right after it. */
  private advance(id: string, sync: MonitorSync): void {
    if (!sync.read) return
    const events = this.snapshot.events[id] ?? NO_EVENTS
    for (const event of events) {
      if (event.seq <= sync.synced) continue
      if (event.seq !== sync.synced + 1) break
      sync.synced = event.seq
    }
  }

  /**
   * Reads a monitor's events after `synced`, following `more`. One read per
   * monitor at a time: a notice that comes meanwhile only says how far the
   * feed got, and the read goes on once if that left a gap. A failed read
   * tries again later (an ended monitor a few times only).
   */
  private readMonitor(id: string, chain = 0): void {
    const client = this.client
    if (!client) return
    const sync = this.monitorSync(id)
    if (sync.reading) return
    sync.reading = true
    sync.during = 0
    const before = sync.synced
    void (async () => {
      try {
        for (let page = 0; page < READ_PAGES; page++) {
          const answer = parseMonitorRead(
            await client.call(this.functions.read, {
              session_id: this.sessionId,
              id,
              after: sync.synced,
            }),
          )
          if (!answer) throw new Error('The events could not be read.')
          if (!this.running || this.client !== client) return
          const held = this.snapshot.events[id]
          if (answer.events.length > 0 || !held) {
            this.set({
              events: {
                ...this.snapshot.events,
                [id]: appendEvents(held ?? NO_EVENTS, answer.events),
              },
            })
          }
          sync.synced = Math.max(sync.synced, answer.next)
          if (!answer.more) break
        }
        sync.read = true
        sync.failures = 0
        // The worker's `next` is how far the feed got; notices since may
        // have gone further.
        sync.seen = Math.max(sync.synced, sync.during)
        this.advance(id, sync)
        sync.reading = false
        const progressed = sync.synced > before || chain === 0
        if (sync.synced < sync.seen && progressed && chain < 4)
          this.readMonitor(id, chain + 1)
      } catch {
        sync.reading = false
        if (!this.running || this.client !== client) return
        sync.failures += 1
        const item = this.item(id)
        if (item && !isLive(item) && sync.failures >= ENDED_READ_TRIES) return
        this.later(backoff(sync.failures), () => this.readMonitor(id))
      }
    })()
  }

  /* ── what the person does ─────────────────────────────────────────── */

  /**
   * Asks the agent to stop `id` (D7). "Stopping…" shows before the call goes
   * out, so a second click finds it stopping and asks nothing; the end comes
   * as a notice, and a list two minutes on catches one that never came.
   */
  stop = async (id: string): Promise<void> => {
    const client = this.client
    const item = this.item(id)
    if (!client || !item || item.state !== 'running' || this.stopsOut.has(id))
      return
    this.stopsOut.add(id)
    this.stopHolds.add(id)
    this.set({
      items: upsertItem(this.snapshot.items, { ...item, state: 'stopping' }),
      stopErrors: without(this.snapshot.stopErrors, id),
    })
    try {
      await client.call(this.functions.stop, {
        session_id: this.sessionId,
        id,
      })
      if (this.stopHolds.has(id)) this.stopsTaken.set(id, this.listsAsked)
      // The worker gives a stop nothing ended back after 120 s; if that
      // notice is lost, this list brings it.
      this.later(STOP_CHECK_MS, () => {
        this.releaseStop(id)
        if (this.item(id)?.state === 'stopping') void this.list()
      })
    } catch (err) {
      // Refused: running again, unless a notice moved it meanwhile.
      this.releaseStop(id)
      const now = this.item(id)
      this.set({
        items:
          now?.state === 'stopping'
            ? upsertItem(this.snapshot.items, { ...now, state: 'running' })
            : this.snapshot.items,
        stopErrors: {
          ...this.snapshot.stopErrors,
          [id]: stopReason(errText(err)),
        },
      })
    } finally {
      this.stopsOut.delete(id)
    }
  }

  /** A shell's output from `after` (default: its last 64 KiB). */
  readShell = async (id: string, after?: number): Promise<ShellRead> => {
    const client = this.client
    if (!client) throw new Error('Not connected to the engine.')
    const payload: Record<string, unknown> = { session_id: this.sessionId, id }
    if (after !== undefined) {
      payload.after = after
      payload.limit = 262_144
    }
    const answer = parseShellRead(
      await client.call(this.functions.read, payload),
    )
    if (!answer) throw new Error('The output could not be read.')
    return answer
  }
}

/* ── hooks ───────────────────────────────────────────────────────────── */

/**
 * The store of one conversation, connected while mounted: `null` without a
 * `harness` (the caller names the conversation's harness when its catalogue
 * row declares `capabilities.background` and the engine has its four
 * functions, `backgroundHarness`). The caller holds a stable object and
 * never redraws on a notice.
 */
export function useBackgroundStore({
  sessionId,
  harness,
  transcript = false,
  options,
}: {
  sessionId: string | null | undefined
  /** The harness whose `<harness>::background::*` it reads; null: none. */
  harness: string | null
  /** A sub-agent's transcript (its session's parent is the conversation). */
  transcript?: boolean
  options?: Omit<BackgroundStoreOptions, 'transcript'>
}): BackgroundStore | null {
  const session = harness && sessionId ? sessionId : null
  // biome-ignore lint/correctness/useExhaustiveDependencies: one store per conversation, harness and mode; the options are read when it is made.
  const store = useMemo(
    () =>
      session && harness
        ? new BackgroundStore(session, harness, { ...options, transcript })
        : null,
    [session, harness, transcript],
  )
  useEffect(() => {
    if (!store) return
    store.start()
    return () => store.dispose()
  }, [store])
  return store
}

const noSubscribe = () => () => {}

/**
 * A slice of the store, redrawn only when it changes. `select` must return
 * what the snapshot holds (an item, an array), not a fresh object.
 */
export function useBackgroundSelector<T>(
  store: BackgroundStore | null,
  select: (snapshot: BackgroundSnapshot) => T,
): T {
  const read = () => select(store ? store.getSnapshot() : EMPTY)
  // The same read on a server render (static markup in tests).
  return useSyncExternalStore(store ? store.subscribe : noSubscribe, read, read)
}

/** The whole snapshot (the tray and its view). */
export function useBackgroundSnapshot(
  store: BackgroundStore | null,
): BackgroundSnapshot {
  return useBackgroundSelector(store, (snapshot) => snapshot)
}

/**
 * What the transcript reads of a conversation's background work: the chip
 * on a call that started a shell, the live card under a Monitor call. Null
 * outside a conversation whose harness follows it, so a call row draws nothing
 * extra there.
 */
export const BackgroundStoreContext = createContext<BackgroundStore | null>(
  null,
)

export function useBackgroundStoreContext(): BackgroundStore | null {
  return useContext(BackgroundStoreContext)
}

/** The item a call started, or undefined. */
export function useBackgroundItemOfCall(
  functionCallId: string | undefined,
): BackgroundItem | undefined {
  const store = useBackgroundStoreContext()
  return useBackgroundSelector(store, (snapshot) =>
    functionCallId ? snapshot.byToolCallId.get(functionCallId) : undefined,
  )
}

/** The calls whose shell or monitor still runs (a folded batch keeps them). */
export function useLiveBackgroundCalls(): ReadonlySet<string> {
  const store = useBackgroundStoreContext()
  return useBackgroundSelector(store, (snapshot) => snapshot.liveCallIds)
}

export function useMonitorEvents(
  store: BackgroundStore | null,
  id: string,
): readonly MonitorEvent[] {
  return useBackgroundSelector(
    store,
    (snapshot) => snapshot.events[id] ?? NO_EVENTS,
  )
}

export function useStopError(
  store: BackgroundStore | null,
  id: string,
): string | undefined {
  return useBackgroundSelector(store, (snapshot) => snapshot.stopErrors[id])
}

export function useBackgroundSkew(store: BackgroundStore | null): number {
  return useBackgroundSelector(store, (snapshot) => snapshot.skewMs)
}
