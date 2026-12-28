/**
 * What is open in this window (one browser tab of the console): its workspace
 * tabs, columns, panels and widths. Every window has its own. Nothing opened,
 * closed or resized in one changes another.
 *
 * The window's copy is the truth and lives in sessionStorage, so a reload, a
 * reopened tab and a duplicated one bring it back before the engine answers. A
 * window opened fresh starts with a copy of the layout last used on this device
 * (localStorage), else with the one the ADE worker stores.
 *
 * A window has an id (`lib/window-id.ts`), the same after a reload and new in
 * a duplicate, and so
 * have its tabs and panes: a copy of a window that is still open gets its own
 * (`lib/layout-ids.ts`). A window that goes away marks its state as left. One
 * that is not marked may still be there, so its ids are not used again.
 *
 * The ADE worker keeps one layout (`lib/workspace-layout.ts`): that of the
 * window used last, named by its `windowId`. It is what agents read with
 * `ade::workspace::list` and change with `open` and `close`. Only the window it
 * names follows those changes at once. If that one is gone, the next window
 * used takes over what was opened meanwhile (`lib/layout-merge.ts`). One that is
 * on screen then counts as used.
 */

import { errorCode } from '@iii-dev/console-ui/format'
import { withOwnIds } from '@/lib/layout-ids'
import {
  type KnownLayout,
  knownLayout,
  same,
  withFunctionChanges,
  writtenLayout,
} from '@/lib/layout-merge'
import { defaultTabs, newTabId, parseWorkspaceTabs } from '@/lib/workspace-tabs'
import { type WindowIdentity, windowIdentity } from './window-id'
import {
  WORKSPACE_CONFLICT,
  type WorkspaceLayoutValue,
} from './workspace-layout'

const STORAGE_KEY = 'iii-workspace-window'
/** Sets of tab and pane ids that another window has taken over. */
const TAKEN_KEY = 'iii-workspace-window-taken'
const MAX_TAKEN = 64
/** The window the stored layout names, once it was closed, and when. */
const CLOSED_KEY = 'iii-workspace-window-closed'
/** Taken by the first window that starts from a stored layout no window named. */
const UNNAMED = 'stored'

export interface WindowLayoutOptions {
  /** The stored layout; `null` when the ADE worker keeps none. */
  readStored: () => Promise<WorkspaceLayoutValue | null>
  /** Rejects when the stored layout moved past `base`. */
  writeStored: (
    value: WorkspaceLayoutValue,
    base: WorkspaceLayoutValue,
  ) => Promise<void>
}

type StorageName = 'sessionStorage' | 'localStorage'

interface Kept {
  windowId: string
  /** Names this set of tab and pane ids; the window's id in an older entry. */
  ids?: string
  layout: WorkspaceLayoutValue | null
  /** The stored layout was this window's. */
  named?: boolean
  /** It has changes the stored layout lacks. */
  unsaved?: boolean
  /** The stored layout it has taken over, when that doesn't say so yet. */
  known?: KnownLayout
  /** That window is gone, so its ids are free. */
  left?: boolean
}

function read<T>(name: StorageName, key: string): T | null {
  try {
    return JSON.parse(globalThis[name].getItem(key) ?? 'null') as T | null
  } catch {
    return null
  }
}

function save(name: StorageName, key: string, value: unknown): void {
  try {
    globalThis[name].setItem(key, JSON.stringify(value))
  } catch {
    // Storage blocked or full: the window keeps its layout until it reloads.
  }
}

function load(name: StorageName): Kept | null {
  const kept = read<Partial<Kept>>(name, STORAGE_KEY)
  if (typeof kept?.windowId !== 'string') return null
  const usable = kept.layout && parseWorkspaceTabs(kept.layout).length > 0
  return { ...(kept as Kept), layout: usable ? (kept.layout ?? null) : null }
}

const takenIds = () => read<string[]>('localStorage', TAKEN_KEY) ?? []

const idsOf = (kept: Kept) => kept.ids ?? kept.windowId

/** Take a set of ids over; false when another window has it. */
function take(ids: string): boolean {
  const taken = takenIds()
  if (taken.includes(ids)) return false
  save('localStorage', TAKEN_KEY, [...taken, ids].slice(-MAX_TAKEN))
  return true
}

interface Closed {
  windowId: string
  at: number
}

function lastClosed(): Closed | null {
  const closed = read<Closed>('localStorage', CLOSED_KEY)
  return typeof closed?.at === 'number' ? closed : null
}

function forgetClosed(): void {
  if (lastClosed()) save('localStorage', CLOSED_KEY, null)
}

const isVisible = () => document.visibilityState === 'visible'
/** A window that is only reloaded says it left as well, and is back soon. */
const CLOSED_AFTER_MS = 3_000

/** Whether the person is in this window right now. */
const inUse = () => isVisible() && document.hasFocus()

/** What this window starts with: its own state from before a reload, else a
    copy of the window last used on this device. */
function firstState(windowId: string): Kept {
  const last = load('localStorage')
  const mine = load('sessionStorage')
  const ids = newTabId()
  if (mine?.layout) {
    // A duplicated tab finds the layout of the one it was made from.
    const own = mine.windowId === windowId && !takenIds().includes(idsOf(mine))
    if (!own)
      return {
        windowId,
        ids,
        layout: withOwnIds(mine.layout),
        known: mine.known,
      }
    const state = { ...mine, left: false }
    if (last?.windowId === windowId) save('localStorage', STORAGE_KEY, state)
    return state
  }
  if (!last?.layout) return { windowId, layout: null }
  const { known } = last
  if (!last.left || !take(idsOf(last)))
    return { windowId, ids, layout: withOwnIds(last.layout), known }
  const state = { windowId, ids, layout: last.layout, known }
  save('localStorage', STORAGE_KEY, state)
  return state
}

/** The stored layout without what only says whose it is and how old. */
function contentOf(stored: WorkspaceLayoutValue): WorkspaceLayoutValue {
  const {
    revision: _r,
    windowId: _w,
    layoutIds: _i,
    written: _t,
    ...content
  } = stored
  return content
}

export class WindowLayout {
  readonly windowId: string
  private readonly ids: string
  /** This window's layout without the changes still queued in the writer. */
  private settled: WorkspaceLayoutValue | null
  /** The same with them: what is on screen, and what a reload brings back. */
  private shown: WorkspaceLayoutValue | null
  /** The stored layout is this window's: what changes there is meant for it. */
  private named: boolean
  /** `settled` has changes that could not be stored. */
  private unsaved: boolean
  /** The ADE worker keeps no layout, so there is nothing to be named in. */
  private storeless = false
  /** The stored layout `settled` has taken over already. */
  private known: KnownLayout | undefined
  /** The same for `shown`, which can be a step behind. */
  private knownShown: KnownLayout | undefined
  /** Functions' changes are taken over here, but the stored layout doesn't say so yet. */
  private unconfirmed = false
  /** The next window should start from this one once the person uses it. */
  private templateDue = false
  /** A write that makes the stored layout this window's is on its way. */
  private claiming = false
  private readonly listeners = new Set<() => void>()
  /** The stored document each base handed to the writer was read from. */
  private readonly readFrom = new WeakMap<
    WorkspaceLayoutValue,
    WorkspaceLayoutValue
  >()
  /** Bases of changes that are not for the stored layout: it is another window's. */
  private readonly onlyHere = new WeakSet<WorkspaceLayoutValue>()

  constructor(
    private readonly options: WindowLayoutOptions,
    identity: WindowIdentity = windowIdentity(),
  ) {
    const state = firstState(identity.id)
    this.windowId = identity.id
    this.ids = state.ids ?? this.windowId
    this.settled = state.layout
    this.shown = state.layout
    this.named = state.named === true
    this.unsaved = state.unsaved === true
    this.known = state.known
    this.knownShown = state.known
    this.saveOwn()
    this.returned()
    window.addEventListener('pagehide', () => this.mark(true))
    window.addEventListener('pageshow', (event) => {
      if (!event.persisted) return
      // Another window has taken the ids over meanwhile: start with new ones.
      if (takenIds().includes(this.ids)) window.location.reload()
      else this.mark(false)
    })
  }

  private state(left = false): Kept {
    return {
      windowId: this.windowId,
      ids: this.ids,
      layout: this.shown,
      named: this.named,
      unsaved: this.unsaved || !same(this.shown, this.settled),
      known: this.knownShown,
      left,
    }
  }

  private saveOwn(): void {
    save('sessionStorage', STORAGE_KEY, this.state())
  }

  /** Used last on this device: the next window starts from this one. Not from
      one that only heard of something, or took a closed one's place. */
  private saveForNextWindow(): void {
    if (!this.shown) return
    this.templateDue =
      !inUse() && load('localStorage')?.windowId !== this.windowId
    if (!this.templateDue) save('localStorage', STORAGE_KEY, this.state())
  }

  /** The person came to this window or pressed something in it. */
  wasUsed(): void {
    if (this.templateDue && inUse()) this.saveForNextWindow()
  }

  /** It was only reloaded: nobody takes its place. */
  private returned(): void {
    if (lastClosed()?.windowId === this.windowId) forgetClosed()
  }

  /** Say whether this window is gone, and its ids are free with it. */
  mark(left: boolean): void {
    if (!left) this.returned()
    else if (this.named || this.claiming)
      save('localStorage', CLOSED_KEY, {
        windowId: this.windowId,
        at: Date.now(),
      })
    const state = this.state(left)
    save('sessionStorage', STORAGE_KEY, state)
    // The device's copy is another window's once that one is used.
    if (load('localStorage')?.windowId === this.windowId)
      save('localStorage', STORAGE_KEY, state)
  }

  /** This window's layout as far as it is known without asking anybody. */
  initial(): WorkspaceLayoutValue | undefined {
    return this.shown ?? undefined
  }

  /** Keep what the window shows now, for a reload and for the next window. */
  keep(value: WorkspaceLayoutValue): void {
    if (value === this.shown) return
    this.shown = value
    this.knownShown = this.known
    this.saveOwn()
    this.saveForNextWindow()
  }

  /** Whether the stored layout is this window's. */
  isNamed = (): boolean => this.named

  /** Whether using this window should make the stored layout its own. */
  canBeNamed(): boolean {
    return !this.named && !this.storeless
  }

  /** Whether the stored layout should say that this window took over what a
      function changed, so that no other one does. */
  needsConfirming(): boolean {
    return this.named && this.unconfirmed
  }

  /** Whether the window the stored layout names was closed a moment ago, on
      this device, and this one is on screen: it takes its place, though nobody
      has clicked in it yet. */
  canFollowClosed(windowId?: unknown): boolean {
    const closed = lastClosed()
    return (
      isVisible() &&
      closed !== null &&
      Date.now() - closed.at >= CLOSED_AFTER_MS &&
      (windowId === undefined || windowId === closed.windowId)
    )
  }

  /** Call `follow` once that is so. */
  onLastClosed(follow: () => void): () => void {
    let timer: number | undefined
    const look = () => {
      window.clearTimeout(timer)
      const closed = lastClosed()
      if (!closed || !isVisible()) return
      const left = closed.at + CLOSED_AFTER_MS - Date.now()
      timer = window.setTimeout(
        () => {
          if (this.canFollowClosed()) follow()
        },
        Math.max(0, left),
      )
    }
    const onStorage = (event: StorageEvent) => {
      if (event.key === CLOSED_KEY) look()
    }
    look()
    window.addEventListener('storage', onStorage)
    document.addEventListener('visibilitychange', look)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener('storage', onStorage)
      document.removeEventListener('visibilitychange', look)
    }
  }

  /** Whether an empty change is due, to store what this window took over or kept. */
  needsWrite(): boolean {
    return this.named && (this.unconfirmed || this.unsaved)
  }

  /** The person came back to the window: ask again for a store that was missing. */
  retryStore(): void {
    this.storeless = false
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  /** What the window shows. Only the named one has to ask the ADE worker. */
  async read(): Promise<WorkspaceLayoutValue | null> {
    if (this.settled && !this.named) return this.settled
    const before = this.settled
    let stored: WorkspaceLayoutValue | null
    try {
      stored = await this.options.readStored()
    } catch (error) {
      if (this.settled) return this.settled
      throw error
    }
    // A change settled meanwhile is newer than this answer.
    if (!stored || this.settled !== before) return this.settled
    if (!before) return this.copyOf(stored)
    if (!this.isMine(stored)) {
      this.setNamed(false)
      return before
    }
    const next = this.takenOver(before, stored)
    this.known = knownLayout(stored)
    // After a failed write the confirmation goes with the next try.
    this.unconfirmed =
      !this.unsaved && !same(knownLayout(stored), writtenLayout(stored))
    this.settled = next
    this.saveOwn()
    return next
  }

  /** Whether this window wrote the stored layout, with the ids it has now:
      another window may have taken over those it had before. */
  private isMine(stored: WorkspaceLayoutValue): boolean {
    return (
      stored.windowId === this.windowId &&
      (stored.layoutIds ?? stored.windowId) === this.ids
    )
  }

  /** `own` with what functions changed in the stored layout. */
  private takenOver(
    own: WorkspaceLayoutValue,
    stored: WorkspaceLayoutValue,
  ): WorkspaceLayoutValue {
    // Nobody but functions touched it since this window wrote it.
    if (this.isMine(stored) && !this.unsaved) return contentOf(stored)
    const written = writtenLayout(stored)
    const known =
      this.known && this.known.writeId === written?.writeId
        ? this.known
        : // Never written by a window: only what was opened last is known.
          (written ?? { ...knownLayout(stored), activatedAt: 0 })
    return withFunctionChanges(own, known, stored)
  }

  /** The stored layout for a window that has none yet. */
  private copyOf(stored: WorkspaceLayoutValue): WorkspaceLayoutValue {
    const content = contentOf(stored)
    if (parseWorkspaceTabs(content).length === 0) content.tabs = defaultTabs()
    this.settled =
      stored.windowId === undefined && take(UNNAMED)
        ? content
        : withOwnIds(content)
    this.known = knownLayout(stored)
    return this.settled
  }

  /** The base of a change made in this window. */
  async readForWrite(): Promise<WorkspaceLayoutValue | null> {
    let stored: WorkspaceLayoutValue | null
    try {
      stored = await this.options.readStored()
    } catch (error) {
      // The engine is away. The change is this window's all the same.
      // A copy: `settled` may be a base that was read from the store.
      if (this.settled) return { ...this.settled }
      throw error
    }
    this.storeless = stored === null
    if (!stored) return this.settled && { ...this.settled }
    const own = this.settled ?? this.copyOf(stored)
    // Another window has taken its place already, maybe on another device.
    if (lastClosed()?.windowId !== stored.windowId) forgetClosed()
    if (
      !this.isMine(stored) &&
      !inUse() &&
      !this.canFollowClosed(stored.windowId)
    ) {
      // Another window was used since, and this one isn't now (a write that
      // came late, a deleted draft): the stored layout stays that one's.
      const base = { ...own }
      this.onlyHere.add(base)
      return base
    }
    if (inUse()) this.saveForNextWindow()
    const base = { ...this.takenOver(own, stored) }
    this.readFrom.set(base, stored)
    return base
  }

  /** Settle a change computed from what `readForWrite` answered, and store it. */
  async write(
    value: WorkspaceLayoutValue,
    base: WorkspaceLayoutValue,
  ): Promise<void> {
    const stored = this.readFrom.get(base)
    if (!stored) {
      this.settled = value
      if (this.onlyHere.has(base)) this.named = false
      // Nothing to store it in, or nobody there: stored with a later write.
      else this.unsaved = true
      this.changed()
      return
    }
    const { writeId: _before, ...written } = knownLayout(value)
    const writeId = newTabId()
    try {
      this.claiming = true
      await this.options.writeStored(
        {
          ...value,
          windowId: this.windowId,
          layoutIds: this.ids,
          written: { writeId, ...written },
        },
        stored,
      )
    } catch (error) {
      // Another write came first: the writer applies the change again.
      if (errorCode(error) !== WORKSPACE_CONFLICT) {
        this.settled = value
        this.known = knownLayout(stored)
        this.unsaved = true
        this.unconfirmed = false
        this.changed()
      }
      throw error
    } finally {
      this.claiming = false
    }
    this.settled = value
    this.known = undefined
    this.unsaved = false
    this.unconfirmed = false
    this.setNamed(true)
    if (lastClosed()?.windowId !== this.windowId) forgetClosed()
    this.saveForNextWindow()
  }

  private setNamed(named: boolean): void {
    this.named = named
    this.changed()
  }

  private changed(): void {
    this.saveOwn()
    for (const listener of [...this.listeners]) listener()
  }
}
