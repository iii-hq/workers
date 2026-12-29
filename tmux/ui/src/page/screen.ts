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
  /** Resolves once the grid is the pane's, which has to have a size by then. */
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
 * `onFailed`: it could not be drawn at all, and what it was given is gone with it.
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
  let settle: () => void = () => undefined
  const settled = new Promise<void>((resolve) => {
    settle = resolve
  })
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
    settle()
    onResize(cols, rows)
  }

  const root = createRoot(element, {
    onUncaughtError: (error) => {
      if (disposed) return
      console.error('[tmux] the shared terminal could not be drawn', error)
      onFailed()
    },
  })
  const render = (size: number) => {
    if (disposed) return
    root.render(
      createElement(Suspense, { fallback: null }, createElement(Shared, { ref: attach, fontSize: size, onResize: resized })),
    )
  }
  render(fontSize)

  return {
    get cols() {
      return grid.cols
    },
    get rows() {
      return grid.rows
    },
    // Without a limit, and never for one that was closed: a guessed size would
    // resize the window for every other client of the session. A terminal that
    // can't be drawn ends in `onFailed`.
    measured: () => settled,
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
    setFontSize: render,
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
