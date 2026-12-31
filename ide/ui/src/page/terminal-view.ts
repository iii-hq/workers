import {
  components,
  type SharedTerminalHandle,
  type SharedTerminalProps,
} from '@iii-dev/console-ui'
import { type ComponentType, createElement, Suspense } from 'react'
import { createRoot } from 'react-dom/client'
import { TERMINAL_PAGE_SHORTCUTS } from './terminal-keys'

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
  /** Absent where this terminal can't be searched. */
  find?: SharedTerminalHandle['find']
  endFind?: () => void
  canFind?: () => boolean
}

const TEXT_FIELD = 'input, textarea, [contenteditable="true"]'

/** How long loading a terminal may take before its opening is forgotten. */
const OPENING_MS = 10_000
let openedAt = Number.NEGATIVE_INFINITY

/** Somebody has just opened a terminal: it gets the keyboard once it is there. */
export function terminalOpenedByHand(): void {
  openedAt = Date.now()
}

/**
 * Whether a terminal that comes on screen may take the keyboard. Yes when the
 * page around it has it, which the console focuses when it opens one, and when
 * somebody has just opened a terminal and is not writing somewhere: a field that
 * had the focus all along (`asked`) counts only in this page, as its editor.
 *
 * Otherwise no: a terminal also comes on screen with its chat, where the keyboard
 * is the message box's, and with a reload, where nobody has touched the page yet.
 */
export function mayTakeFocus(container: Element, asked: Element | null = null): boolean {
  if (navigator.userActivation?.hasBeenActive === false) return false
  const focused = document.activeElement
  if (focused && focused !== document.body && focused.contains(container)) return true
  if (Date.now() - openedAt > OPENING_MS) return false
  if (!focused?.matches(TEXT_FIELD)) return true
  return focused === asked && !writingOutside(container.closest('[data-iii-ui]'))
}

/** Whether somebody is writing in a field outside `page`, such as the message box. */
export function writingOutside(page: Element | null): boolean {
  const focused = document.activeElement
  return !!focused && focused.matches(TEXT_FIELD) && page?.contains(focused) !== true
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

interface SharedViewOptions {
  Shared: SharedTerminalComponent
  container: HTMLDivElement
  fontSize: number
  onInput: (data: Uint8Array) => void
  onResize: (cols: number, rows: number) => void
  onAtBottom: (atBottom: boolean) => void
  files?: SharedTerminalProps['files']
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
      find: next.find ? (query, step) => next.find?.(query, step) ?? null : undefined,
      endFind: () => next.endFind?.(),
      canFind: () => next.canFind?.() ?? false,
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
          pageShortcuts: TERMINAL_PAGE_SHORTCUTS,
          files: options.files,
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
