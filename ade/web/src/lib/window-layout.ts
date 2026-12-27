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
 * A copy of a window that is still open gets ids of its own
 * (`lib/layout-ids.ts`). A window that goes away marks its layout as left, so
 * one that is not marked belongs to a window that is still there.
 *
 * The ADE worker keeps one layout (`lib/workspace-layout.ts`): that of the
 * window used last, named by its `windowId`. It is what agents read with
 * `ade::workspace::list` and change with `open` and `close`. Only the window it
 * names follows those changes, so an agent's `open` lands in one window. Using
 * another window writes that one's layout there and makes it the named one. An
 * `open` no window has followed (all closed, or asleep) stays in the stored
 * layout, and the next window used shows it.
 */

import { errorCode } from '@iii-dev/console-ui/format'
import { withOwnIds } from '@/lib/layout-ids'
import {
  newTabId,
  parseActivation,
  parseWorkspaceTabs,
  type WorkspaceTab,
} from '@/lib/workspace-tabs'
import {
  WORKSPACE_CONFLICT,
  type WorkspaceLayoutValue,
} from './workspace-layout'

const STORAGE_KEY = 'iii-workspace-window'

export interface WindowLayoutOptions {
  windowId: () => Promise<string>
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
  layout: WorkspaceLayoutValue
  /** The page that keeps it, new at every load. */
  page: string
  /** That page is gone, so its ids are free. */
  left?: boolean
}

function load(name: StorageName): Kept | null {
  try {
    const kept = JSON.parse(globalThis[name].getItem(STORAGE_KEY) ?? 'null')
    return kept?.layout && parseWorkspaceTabs(kept.layout).length > 0
      ? (kept as Kept)
      : null
  } catch {
    return null
  }
}

function save(name: StorageName, kept: Kept): void {
  try {
    globalThis[name].setItem(STORAGE_KEY, JSON.stringify(kept))
  } catch {
    // Storage blocked or full: the window keeps its layout until it reloads.
  }
}

/** The layout this window starts with: its own from before a reload, else a
    copy of the one last used on this device. */
function firstLayout(page: string): WorkspaceLayoutValue | null {
  const mine = load('sessionStorage')
  const last = load('localStorage')
  const kept = mine ?? last
  if (!kept) return null
  // A browser that drops a sleeping tab gives it no chance to say it left.
  const discarded = (document as { wasDiscarded?: boolean }).wasDiscarded
  const free = kept.left || (mine !== null && discarded === true)
  const ids = (from: Kept) =>
    parseWorkspaceTabs(from.layout).map((tab) => tab.id)
  // Reopened after another window started from this one's layout.
  const taken =
    mine !== null &&
    last !== null &&
    !last.left &&
    last.page !== mine.page &&
    ids(last).some((id) => ids(mine).includes(id))
  const layout = free && !taken ? kept.layout : withOwnIds(kept.layout)
  save('sessionStorage', { layout, page })
  // The ids are in use again, so the next window must not take them too.
  if (layout === kept.layout && last?.page === kept.page)
    save('localStorage', { layout, page })
  return layout
}

/** The stored layout without what only says whose it is and how old. */
function contentOf(stored: WorkspaceLayoutValue): WorkspaceLayoutValue {
  const { revision: _revision, windowId: _windowId, ...content } = stored
  return content
}

/** Whether a function opened something that no window has followed yet. */
export function hasWaitingOpen(layout: WorkspaceLayoutValue): boolean {
  const activation = parseActivation(layout)
  return activation?.by === 'function' && activation.at > 0
}

/** Say that a window has followed the function's `open`. */
export function withOpenFollowed(
  layout: WorkspaceLayoutValue,
): WorkspaceLayoutValue {
  return hasWaitingOpen(layout) ? { ...layout, activatedBy: 'browser' } : layout
}

/**
 * `own` with the tab a function opened in `stored`. Both may have grown from
 * the same tab, so one that only gained screens is replaced, and any other is
 * added beside this window's tabs.
 */
export function withWaitingOpen(
  own: WorkspaceLayoutValue,
  stored: WorkspaceLayoutValue,
): WorkspaceLayoutValue {
  const activation = parseActivation(stored)
  const opened = parseWorkspaceTabs(stored).find(
    (tab) => tab.id === activation?.tabId,
  )
  if (!hasWaitingOpen(stored) || !activation || !opened) return own
  const tabs = parseWorkspaceTabs(own)
  const same = tabs.find((tab) => tab.id === opened.id)
  const grown =
    same?.screens.every(
      (screen) => screen === null || opened.screens.includes(screen),
    ) ?? false
  const placed: WorkspaceTab =
    same && !grown ? { ...opened, id: newTabId() } : opened
  return {
    ...own,
    tabs: grown
      ? tabs.map((tab) => (tab.id === placed.id ? placed : tab))
      : [...tabs, placed],
    activeTabId: placed.id,
    activatedAt: activation.at,
    activatedBy: 'function',
  }
}

export class WindowLayout {
  private readonly page = newTabId()
  /** This window's layout without the changes still queued in the writer. */
  private settled: WorkspaceLayoutValue | null = firstLayout(this.page)
  /** The same with them: what is on screen, and what a reload brings back. */
  private shown: WorkspaceLayoutValue | null = this.settled
  /** The stored layout is this window's: what changes there is meant for it. */
  private named = false
  /** The ADE worker keeps no layout, so there is nothing to be named in. */
  private storeless = false
  private readonly listeners = new Set<() => void>()
  /** The stored document each base handed to a writer was read from. */
  private readonly readFrom = new WeakMap<
    WorkspaceLayoutValue,
    WorkspaceLayoutValue
  >()

  constructor(private readonly options: WindowLayoutOptions) {
    window.addEventListener('pagehide', () => this.mark(true))
    window.addEventListener('pageshow', (event) => {
      if (event.persisted) this.mark(false)
    })
  }

  /** Say whether this window is gone, and its ids are free with it. */
  mark(left: boolean): void {
    if (!this.shown) return
    const kept = { layout: this.shown, page: this.page, left }
    save('sessionStorage', kept)
    // The device's copy is another window's once that one is used.
    if (load('localStorage')?.page === this.page) save('localStorage', kept)
  }

  /** This window's layout as far as it is known without asking anybody. */
  initial(): WorkspaceLayoutValue | undefined {
    return this.shown ?? undefined
  }

  /** Keep what the window shows now, for a reload and for the next window. */
  keep(value: WorkspaceLayoutValue): void {
    if (value === this.shown) return
    this.shown = value
    const kept = { layout: value, page: this.page }
    save('sessionStorage', kept)
    save('localStorage', kept)
  }

  /** Whether the stored layout is this window's. */
  isNamed = (): boolean => this.named

  /** Whether using this window should make the stored layout its own. */
  canBeNamed(): boolean {
    return !this.named && !this.storeless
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
    const stored = await this.options.readStored()
    if (!stored) return this.settled
    if (!this.settled) return this.copyOf(stored)
    if (stored.windowId !== (await this.options.windowId())) {
      this.setNamed(false)
      return this.settled
    }
    this.settled = contentOf(stored)
    return this.settled
  }

  /** The stored layout for a window that has none yet. */
  private copyOf(stored: WorkspaceLayoutValue): WorkspaceLayoutValue {
    this.settled =
      stored.windowId === undefined
        ? contentOf(stored)
        : withOwnIds(contentOf(stored))
    return this.settled
  }

  /** The base of a change made in this window. */
  async readForWrite(): Promise<WorkspaceLayoutValue | null> {
    let stored: WorkspaceLayoutValue | null
    let windowId: string
    try {
      stored = await this.options.readStored()
      windowId = await this.options.windowId()
    } catch (error) {
      // The engine is away. The change is this window's all the same.
      // A copy: `settled` may be a base that was read from the store.
      if (this.settled) return { ...this.settled }
      throw error
    }
    this.storeless = stored === null
    if (!stored) return this.settled && { ...this.settled }
    const base =
      this.named && stored.windowId === windowId
        ? contentOf(stored)
        : { ...withWaitingOpen(this.settled ?? this.copyOf(stored), stored) }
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
      // Nothing to store it in, or nobody there: the next change does it.
      this.settled = value
      this.setNamed(false)
      return
    }
    try {
      const windowId = await this.options.windowId()
      await this.options.writeStored({ ...value, windowId }, stored)
    } catch (error) {
      this.setNamed(false)
      // Another write came first: the writer applies the change again.
      if (errorCode(error) !== WORKSPACE_CONFLICT) this.settled = value
      throw error
    }
    this.settled = value
    this.setNamed(true)
    // This window was used last on this device: the next one starts from it.
    save('localStorage', { layout: this.shown ?? value, page: this.page })
  }

  private setNamed(named: boolean): void {
    if (this.named === named) return
    this.named = named
    for (const listener of [...this.listeners]) listener()
  }
}
