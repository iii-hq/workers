/**
 * What the tmux client is drawn on: the console's shared terminal where the
 * console has one, tmux's own xterm (`xterm-screen.ts`) on a console from
 * before it.
 */

import { components, type SharedTerminalHandle, type SharedTerminalProps } from '@iii-dev/console-ui'
import { type ComponentType, createElement, Suspense } from 'react'
import { createRoot } from 'react-dom/client'

export interface TmuxScreen {
  /** The grid that is drawn; 80x24 until it was measured. */
  readonly cols: number
  readonly rows: number
  /** Resolves once the grid is the pane's as it is now, which has to have a size. */
  measured(): Promise<void>
  write(bytes: Uint8Array): void
  /** Clears screen and scrollback, for a client that starts over. */
  reset(): void
  focus(): void
  setFontSize(size: number): void
  dispose(): void
}

export interface ScreenOptions {
  container: HTMLElement
  fontSize: number
  /** What somebody types, and the terminal's own answers to the program. */
  onInput(bytes: Uint8Array): void
  onResize(cols: number, rows: number): void
}

type SharedTerminalComponent = ComponentType<SharedTerminalProps>

/** The shared terminal says a new grid 150 ms after its pane stopped changing,
    and nothing where the grid stayed the same. */
const GRID_SAID_MS = 300

/** A pane mid-layout or inside a hidden tab measures as a sliver or nothing. */
export function measurable(container: Element): boolean {
  const rect = container.getBoundingClientRect()
  return rect.width >= 40 && rect.height >= 24
}

/**
 * The console's shared terminal, or null on a console from before it. Read from
 * the `components` record: a named import would fail to load on that console.
 */
export function sharedTerminal(): SharedTerminalComponent | null {
  return (components as { SharedTerminal?: SharedTerminalComponent } | undefined)?.SharedTerminal ?? null
}

/**
 * In a React root of its own, so that the page starts and ends it like an xterm.
 * `onFailed`: its engine didn't start or has broken, and what it was given is gone
 * with it. Its own way out isn't waited for: tmux's xterm draws more glyphs, and
 * scrolls by swiping.
 */
export function sharedScreen(
  Shared: SharedTerminalComponent,
  { container, fontSize, onInput, onResize }: ScreenOptions,
  onFailed: () => void,
): TmuxScreen {
  const element = document.createElement('div')
  element.className = 'tmux-shared-screen'
  element.tabIndex = -1
  container.appendChild(element)

  let disposed = false
  let handle: SharedTerminalHandle | null = null
  const grid = { cols: 80, rows: 24 }
  /** The pane's size when `grid` was said; null before the first time. */
  let measuredAt: string | null = null
  let said: (() => void)[] = []
  const paneSize = () => `${element.clientWidth}x${element.clientHeight}`
  const nextGrid = () => new Promise<void>((resolve) => void said.push(resolve))
  // Asked for before React had made the terminal.
  let waiting: ((terminal: SharedTerminalHandle) => void)[] = []
  const drive = (action: (terminal: SharedTerminalHandle) => void) => {
    if (disposed) return
    if (handle) action(handle)
    else waiting.push(action)
  }
  const attach = (next: SharedTerminalHandle | null) => {
    if (!next || handle || disposed) return
    handle = next
    next.onData(onInput)
    for (const action of waiting) action(next)
    waiting = []
  }
  const resized = (cols: number, rows: number) => {
    if (disposed) return
    Object.assign(grid, { cols, rows })
    measuredAt = paneSize()
    for (const tell of said) tell()
    said = []
    onResize(cols, rows)
  }
  // The pane may have changed while it was hidden, or was a sliver the last time:
  // the grid of back then would resize the window for every other client of the
  // session. For the same reason the first one is waited for without a limit, and
  // nothing is said for a terminal that was closed. One that can't be drawn ends
  // in `onFailed`.
  const measured = async () => {
    if (measuredAt === null) await nextGrid()
    while (!disposed && (measuredAt !== paneSize() || !measurable(element))) {
      const size = paneSize()
      const quiet = new Promise<void>((resolve) => window.setTimeout(resolve, GRID_SAID_MS))
      await Promise.race([nextGrid(), quiet])
      if (size === paneSize()) measuredAt = size
    }
    if (disposed) await new Promise<never>(() => undefined)
  }

  const failed = (error: unknown) => {
    if (disposed) return
    console.error('[tmux] the shared terminal could not be drawn', error)
    onFailed()
  }
  const root = createRoot(element, { onUncaughtError: failed })
  const render = (size: number) => {
    if (disposed) return
    root.render(
      createElement(
        Suspense,
        { fallback: null },
        createElement(Shared, { ref: attach, fontSize: size, onResize: resized, onError: failed }),
      ),
    )
  }
  let shownSize = fontSize
  render(fontSize)

  return {
    get cols() {
      return grid.cols
    },
    get rows() {
      return grid.rows
    },
    measured,
    write: (bytes) => drive((terminal) => terminal.write(bytes)),
    reset: () => drive((terminal) => terminal.reset()),
    focus: () => {
      // Taken now, not once the terminal has loaded: somebody may be writing
      // somewhere else by then, and keeps the keyboard.
      const focused = () => element.contains(document.activeElement)
      if (!focused()) element.focus({ preventScroll: true })
      drive((terminal) => {
        if (focused()) terminal.focus()
      })
    },
    setFontSize: (size) => {
      // Other letters, another grid, though the pane is as large as before.
      if (size !== shownSize && measuredAt !== null) measuredAt = ''
      shownSize = size
      render(size)
    },
    dispose: () => {
      if (disposed) return
      disposed = true
      handle?.dispose()
      element.remove()
      // The page ends it from an effect, while React is still committing, and
      // React refuses to unmount another root right then.
      queueMicrotask(() => root.unmount())
    },
  }
}
