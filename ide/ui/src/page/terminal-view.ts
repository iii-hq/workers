import {
  components,
  type PageShortcut,
  type SharedTerminalHandle,
  type SharedTerminalProps,
} from '@iii-dev/console-ui'
import { type ComponentType, createElement, Suspense } from 'react'
import { createRoot } from 'react-dom/client'

/**
 * What a session drives, whichever engine draws it: the console's shared
 * terminal where the console has one, the pane's own xterm otherwise.
 */
export interface TerminalView {
  /** Output for the screen. The viewport follows it only from the bottom. */
  write(data: Uint8Array): void
  /** Clears screen and scrollback, for a replay that starts over. */
  reset(): void
  focus(): void
  scrollToBottom(): void
  setFontSize(size: number): void
}

/**
 * Whether a terminal that comes on screen may take the keyboard: when nothing
 * has it, or the page around it, which the console focuses when it opens one, or
 * still what had it in this page when the terminal was `asked` for (its button,
 * the editor). Never from another page: a terminal also comes on screen with its
 * chat, and then the keyboard belongs to the message box. And never in a window
 * nobody has touched yet, where everything comes back by itself after a reload.
 */
export function mayTakeFocus(container: Element, asked: Element | null = null): boolean {
  if (navigator.userActivation?.hasBeenActive === false) return false
  const focused = document.activeElement
  if (!focused || focused.contains(container)) return true
  return focused === asked && container.closest('[data-iii-ui]')?.contains(focused) === true
}

type SharedTerminalComponent = ComponentType<SharedTerminalProps>

/**
 * The console's shared terminal, or null on a console from before it. Read from
 * the `components` record: a named import would fail to load on that console.
 */
export function sharedTerminalComponent(): SharedTerminalComponent | null {
  const { SharedTerminal } = components as {
    SharedTerminal?: SharedTerminalComponent
  }
  return SharedTerminal ?? null
}

/** Hides the terminal from inside it: ⌘J like VS Code, and Ctrl+`. */
export const TOGGLE_TERMINAL_SHORTCUT: PageShortcut = {
  mac: ['Mod+J', 'Ctrl+`'],
  other: ['Ctrl+`'],
}
const PAGE_SHORTCUTS = [TOGGLE_TERMINAL_SHORTCUT]

interface SharedViewOptions {
  Shared: SharedTerminalComponent
  container: HTMLDivElement
  fontSize: number
  onInput: (data: Uint8Array) => void
  onResize: (cols: number, rows: number) => void
  onAtBottom: (atBottom: boolean) => void
  /** The terminal takes output from now on; it keeps it until it can draw. */
  onReady: (view: TerminalView) => void
  /** It could not be drawn at all, neither on its engine nor on its fallback. */
  onFailed: () => void
}

/**
 * Mounts the shared terminal in a React root of its own inside `container`, so
 * a session starts and ends it the way it does an xterm.
 */
export function createSharedView(options: SharedViewOptions): {
  dispose: () => void
} {
  const element = document.createElement('div')
  element.className = 'shui-xterm-host'
  options.container.appendChild(element)
  const root = createRoot(element, {
    onUncaughtError: (error) => {
      if (disposed) return
      console.error('[shell-ui] the shared terminal could not be drawn', error)
      options.onFailed()
    },
  })
  let handle: SharedTerminalHandle | null = null
  let disposed = false

  const attach = (next: SharedTerminalHandle | null) => {
    if (!next || handle || disposed) return
    handle = next
    next.onData(options.onInput)
    next.onScroll(() => options.onAtBottom(next.isAtBottom()))
    options.onReady({
      write: (data) => {
        const following = next.isAtBottom()
        next.write(data)
        // Only when the output left it behind: scrolling redraws every row.
        if (following && !next.isAtBottom()) next.scrollToBottom()
      },
      reset: () => {
        next.reset()
        options.onAtBottom(true)
      },
      focus: () => next.focus(),
      scrollToBottom: () => next.scrollToBottom(),
      setFontSize: render,
    })
  }

  function render(fontSize: number) {
    if (disposed) return
    root.render(
      createElement(
        Suspense,
        { fallback: null },
        createElement(options.Shared, {
          ref: attach,
          fontSize,
          onResize: options.onResize,
          pageShortcuts: PAGE_SHORTCUTS,
        }),
      ),
    )
  }
  render(options.fontSize)

  return {
    dispose: () => {
      if (disposed) return
      disposed = true
      handle?.dispose()
      element.remove()
      // The pane ends it from an effect, while React is still committing, and
      // React refuses to unmount another root right then.
      queueMicrotask(() => root.unmount())
    },
  }
}
