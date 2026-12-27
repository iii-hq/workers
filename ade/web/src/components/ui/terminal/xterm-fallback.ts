import { FitAddon } from '@xterm/addon-fit'
import { WebLinksAddon } from '@xterm/addon-web-links'
import { type ITheme, Terminal } from '@xterm/xterm'
import '@xterm/xterm/css/xterm.css'
import type { TerminalBackend } from './backend'
import type { GhosttyTheme } from './src/core'
import type { GhosttyTerminalFont } from './src/surface'
import { rgbString } from './theme'

export interface XtermFallbackOptions {
  theme: GhosttyTheme
  font?: GhosttyTerminalFont
  /** Typed input and the terminal's own answers to the program, as a string. */
  onData: (data: string) => void
  /** Binary input (mouse reports), byte for byte in a string. */
  onBinary: (data: string) => void
  /** The grid that fits, once it settles. */
  onResize: (cols: number, rows: number) => void
  /** The viewport moved from the user's own scrolling. */
  onScroll: () => void
  /** Whether this text is a link the terminal may open (http/https only). */
  canOpenLink: (text: string) => boolean
  /** Open the link; called only on a click of a link `canOpenLink` passed. */
  openLink: (text: string) => void
}

/* xterm's named ANSI slots, in the order Ghostty's palette holds them. */
const ANSI_KEYS = [
  'black',
  'red',
  'green',
  'yellow',
  'blue',
  'magenta',
  'cyan',
  'white',
  'brightBlack',
  'brightRed',
  'brightGreen',
  'brightYellow',
  'brightBlue',
  'brightMagenta',
  'brightCyan',
  'brightWhite',
] as const

function xtermTheme(theme: GhosttyTheme): ITheme {
  const result: ITheme = {
    background: rgbString(theme.background),
    foreground: rgbString(theme.foreground),
    cursor: rgbString(theme.cursor),
    ...(theme.selectionBackground
      ? { selectionBackground: theme.selectionBackground }
      : {}),
  }
  theme.palette?.slice(0, 16).forEach((color, index) => {
    result[ANSI_KEYS[index]] = rgbString(color)
  })
  return result
}

/**
 * A terminal on xterm, for when the Ghostty engine can't start (no
 * WebAssembly, a failed download). It carries the same `TerminalBackend` as the
 * engine, so the component drives either the same way.
 *
 * No clipboard addon is loaded, on purpose: without it xterm has no OSC 52
 * handler, so a program can neither read the clipboard nor write it. The system
 * clipboard is never read — paste is the browser's own event on the user's key.
 */
export function createXtermFallback(
  host: HTMLElement,
  options: XtermFallbackOptions,
): TerminalBackend {
  const terminal = new Terminal({
    fontFamily: options.font?.family,
    fontSize: options.font?.size,
    theme: xtermTheme(options.theme),
    scrollback: 10_000,
  })
  const fit = new FitAddon()
  terminal.loadAddon(fit)
  // WebLinksAddon matches only http(s); the gate is checked again so the rule
  // lives in one place, and it fires on a click, never on output or hover.
  terminal.loadAddon(
    new WebLinksAddon((_event, uri) => {
      if (options.canOpenLink(uri)) options.openLink(uri)
    }),
  )
  terminal.open(host)

  const data = terminal.onData(options.onData)
  const binary = terminal.onBinary(options.onBinary)
  const resized = terminal.onResize(({ cols, rows }) =>
    options.onResize(cols, rows),
  )
  const scrolled = terminal.onScroll(() => options.onScroll())

  let grid: { cols: number; rows: number } | null = null
  const apply = () => {
    if (grid) {
      terminal.resize(grid.cols, grid.rows)
      return
    }
    // In a hidden panel the addon reads the CSS size "100%" as 100px, and the
    // program would redraw at a few columns.
    const { width, height } = host.getBoundingClientRect()
    if (width < 40 || height < 24) return
    try {
      fit.fit()
    } catch {
      // Not measured yet: the next resize observes the real size.
    }
  }
  const observer = new ResizeObserver(apply)
  observer.observe(host)
  apply()

  let disposed = false
  return {
    write: (text) => {
      if (!disposed) terminal.write(text)
    },
    setGrid: (next) => {
      if (disposed) return
      grid = next
      apply()
    },
    focus: () => {
      if (!disposed) terminal.focus()
    },
    reset: () => {
      if (!disposed) terminal.reset()
    },
    scrollToBottom: () => {
      if (!disposed) terminal.scrollToBottom()
    },
    isAtBottom: () => {
      if (disposed) return true
      const buffer = terminal.buffer.active
      return buffer.viewportY >= buffer.baseY
    },
    setTheme: (theme) => {
      if (!disposed) terminal.options.theme = xtermTheme(theme)
    },
    setFont: (font) => {
      if (disposed) return
      if (font.family) terminal.options.fontFamily = font.family
      if (font.size) terminal.options.fontSize = font.size
      apply()
    },
    dispose: () => {
      if (disposed) return
      disposed = true
      observer.disconnect()
      data.dispose()
      binary.dispose()
      resized.dispose()
      scrolled.dispose()
      terminal.dispose()
    },
  }
}
