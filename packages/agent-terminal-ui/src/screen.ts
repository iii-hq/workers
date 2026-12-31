import { components, type SharedTerminalHandle, type SharedTerminalProps } from '@iii-dev/console-ui'
import { FitAddon } from '@xterm/addon-fit'
import { Terminal } from '@xterm/xterm'
import { type ComponentType, createElement, Suspense } from 'react'
import { createRoot } from 'react-dom/client'

/**
 * What the agent's output is drawn on: the console's shared terminal where the
 * console has one, this package's own xterm on a console from before it.
 */
export interface AgentScreen {
  /** The grid, 80x24 until it was measured. */
  readonly cols: number
  readonly rows: number
  /** Waits for the pane's real grid; a pane that shows nothing has none. */
  measured(): Promise<void>
  write(bytes: Uint8Array): void
  /** Clears screen and scrollback, for a replay that starts over. */
  reset(): void
  focus(): void
  setFontSize(size: number): void
  dispose(): void
}

interface ScreenOptions {
  container: HTMLElement
  fontSize: number
  /** What somebody types, and the terminal's own answers to the program. */
  onInput: (bytes: Uint8Array) => void
  onResize: (cols: number, rows: number) => void
}

type SharedTerminalComponent = ComponentType<SharedTerminalProps>

/** How long an agent waits for its terminal's size before it starts without. */
const MEASURE_MS = 5_000

/**
 * The console's shared terminal, or null on a console from before it. Read from
 * the `components` record: a named import would fail to load on that console.
 */
function sharedTerminal(): SharedTerminalComponent | null {
  return (components as { SharedTerminal?: SharedTerminalComponent } | undefined)?.SharedTerminal ?? null
}

/**
 * `onSharedFailed`: the shared terminal could not be drawn at all. What it was
 * given is gone with it, so the page starts over with `own`.
 */
export function createScreen(options: ScreenOptions & { own: boolean; onSharedFailed: () => void }): AgentScreen {
  const Shared = options.own ? null : sharedTerminal()
  return Shared ? sharedScreen(Shared, options, options.onSharedFailed) : xtermScreen(options)
}

const nextFrame = () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))

/** In a React root of its own, so that a session starts and ends it like an xterm. */
function sharedScreen(Shared: SharedTerminalComponent, options: ScreenOptions, onFailed: () => void): AgentScreen {
  const { container } = options
  const element = document.createElement('div')
  element.className = 'agent-terminal-screen'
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
    next.onData(options.onInput)
    for (const action of waiting) action(next)
    waiting = []
  }
  const onResize = (cols: number, rows: number) => {
    if (disposed) return
    Object.assign(grid, { cols, rows })
    settle()
    options.onResize(cols, rows)
  }

  const root = createRoot(element, {
    onUncaughtError: (error) => {
      if (disposed) return
      console.error('[agent-terminal] the shared terminal could not be drawn', error)
      onFailed()
      settle()
    },
  })
  const render = (fontSize: number) => {
    if (disposed) return
    root.render(createElement(Suspense, { fallback: null }, createElement(Shared, { ref: attach, fontSize, onResize })))
  }
  render(options.fontSize)

  return {
    get cols() {
      return grid.cols
    },
    get rows() {
      return grid.rows
    },
    async measured() {
      await nextFrame()
      if (container.clientWidth === 0 || container.clientHeight === 0) return
      let timer = 0
      const enough = new Promise<void>((resolve) => {
        timer = window.setTimeout(resolve, MEASURE_MS)
      })
      await Promise.race([settled, enough])
      window.clearTimeout(timer)
    },
    write: (bytes) =>
      drive((terminal) => {
        const following = terminal.isAtBottom()
        terminal.write(bytes)
        // Only when the output left it behind: scrolling redraws every row.
        if (following && !terminal.isAtBottom()) terminal.scrollToBottom()
      }),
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
      settle()
      handle?.dispose()
      element.remove()
      // The page ends it from an effect, while React is still committing, and
      // React refuses to unmount another root right then.
      queueMicrotask(() => root.unmount())
    },
  }
}

function xtermScreen({ container, fontSize, onInput, onResize }: ScreenOptions): AgentScreen {
  const term = new Terminal({
    fontSize,
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
    // The colours `styles.css` gives the shared terminal.
    theme: { background: '#1a1b1e', foreground: '#e6e6e6', cursor: '#e6e6e6' },
    scrollback: 10_000,
  })
  const addon = new FitAddon()
  term.loadAddon(addon)
  term.open(container)
  const encoder = new TextEncoder()
  term.onData((data) => onInput(encoder.encode(data)))
  term.onResize(({ cols, rows }) => onResize(cols, rows))
  const fit = () => {
    try {
      addon.fit()
    } catch {
      // A pane mid-layout or mid-teardown; the observer fits it again.
    }
  }
  const observer = new ResizeObserver(fit)
  observer.observe(container)

  return {
    get cols() {
      return term.cols
    },
    get rows() {
      return term.rows
    },
    async measured() {
      // Let layout settle, so that the first fit measures the real pane.
      await nextFrame()
      fit()
    },
    write: (bytes) => term.write(bytes),
    reset: () => term.reset(),
    focus: () => term.focus(),
    setFontSize(size) {
      term.options.fontSize = size
      fit()
    },
    dispose() {
      observer.disconnect()
      term.dispose()
    },
  }
}
