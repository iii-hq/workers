import { FitAddon } from '@xterm/addon-fit'
import { WebLinksAddon } from '@xterm/addon-web-links'
import { type ITheme, Terminal } from '@xterm/xterm'
import '@xterm/xterm/css/xterm.css'
import type { TerminalBackend } from './backend'
import type { GhosttyTheme } from './src/core'
import type { GhosttyTerminalFont } from './src/surface'
import { rgbString } from './theme'
import { type TerminalKey, withModifier } from './touch-keys'

export interface XtermFallbackOptions {
  theme: GhosttyTheme
  font?: GhosttyTerminalFont
  /** Typed input, as a string. */
  onData: (data: string) => void
  /** The terminal's own answers to the program's queries. */
  onReply: (data: string) => void
  /** Binary input (mouse reports), byte for byte in a string. */
  onBinary: (data: string) => void
  /** The grid that fits, once it settles. */
  onResize: (cols: number, rows: number) => void
  /** The viewport moved from the user's own scrolling. */
  onScroll: () => void
  /** The marked text has changed, or is gone. */
  onSelectionChange: () => void
  /** A key the page keeps for itself: it goes there, not into the program. */
  isPageShortcut: (event: KeyboardEvent) => boolean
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

const ARROWS: Record<string, string> = {
  ArrowUp: 'A',
  ArrowDown: 'B',
  ArrowRight: 'C',
  ArrowLeft: 'D',
}

/** What xterm sends for the keys of `TOUCH_KEYS` and Enter; it has no call for that. */
export function xtermKey(key: TerminalKey, applicationKeys: boolean): string {
  const arrow = ARROWS[key.key]
  if (arrow) {
    const modifier = 1 + (key.altKey ? 2 : 0) + (key.ctrlKey ? 4 : 0)
    if (modifier > 1) return `\x1b[1;${modifier}${arrow}`
    return `\x1b${applicationKeys ? 'O' : '['}${arrow}`
  }
  const plain =
    key.key === 'Escape'
      ? '\x1b'
      : key.key === 'Tab'
        ? '\t'
        : key.key === 'Enter'
          ? '\r'
          : key.ctrlKey
            ? withModifier(key.key, 'ctrl')
            : key.key
  return key.altKey ? `\x1b${plain}` : plain
}

/**
 * xterm hands over its answers like typed input. They have a form of their own:
 * CSI ending in c, n, R or $y (DA, status, cursor position, DECRQM), DCS
 * (DECRQSS) and OSC (colours). Modified F3 looks like a cursor position report.
 */
const REPLY =
  // biome-ignore lint/suspicious/noControlCharactersInRegex: escape sequences
  /^(?:\x1b\[[?>]?[\d;]*(?:[cnR]|\$y)|\x1bP[\s\S]*?\x1b\\|\x1b\][\s\S]*?(?:\x07|\x1b\\))+$/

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
  // One rule for a bare address and for an OSC 8 link, whose text can say
  // anything: the main button only (xterm reports every one), and only what may
  // open. Without a handler of ours xterm asks with the browser's own dialog.
  const activate = (event: MouseEvent, uri: string) => {
    if (event.button === 0 && options.canOpenLink(uri)) options.openLink(uri)
  }
  const terminal = new Terminal({
    cursorBlink: true,
    lineHeight: 1.2,
    linkHandler: { activate },
    fontFamily: options.font?.family,
    fontSize: options.font?.size,
    theme: xtermTheme(options.theme),
    scrollback: 10_000,
  })
  const fit = new FitAddon()
  terminal.loadAddon(fit)
  terminal.loadAddon(new WebLinksAddon(activate))
  terminal.attachCustomKeyEventHandler(
    (event) => !options.isPageShortcut(event),
  )
  terminal.open(host)

  /** xterm parses old output, whose queries get no answer. */
  let replaying = false
  const data = terminal.onData((text) => {
    if (!REPLY.test(text)) options.onData(text)
    else if (!replaying) options.onReply(text)
  })
  const binary = terminal.onBinary(options.onBinary)
  const scrolled = terminal.onScroll(() => options.onScroll())
  const selected = terminal.onSelectionChange(options.onSelectionChange)

  // The word an on-screen keyboard holds back.
  let composed = ''
  terminal.textarea?.addEventListener('compositionupdate', (event) => {
    composed = event.data
  })
  terminal.textarea?.addEventListener('compositionend', () => {
    composed = ''
  })

  let grid: { cols: number; rows: number } | null = null
  let fitting = { cols: 0, rows: 0 }
  /** The grid that fits the element; undefined while it can't be measured. */
  const measure = () => {
    // In a hidden panel the addon reads the CSS size "100%" as 100px, and the
    // program would redraw at a few columns.
    const { width, height } = host.getBoundingClientRect()
    if (width < 40 || height < 24) return
    try {
      const { cols = NaN, rows = NaN } = fit.proposeDimensions() ?? {}
      if (Number.isFinite(cols) && Number.isFinite(rows)) return { cols, rows }
    } catch {
      // Not measured yet: the next resize observes the real size.
    }
  }
  const apply = () => {
    const fits = measure()
    const drawn = grid ?? fits
    if (drawn) terminal.resize(drawn.cols, drawn.rows)
    if (!fits || (fits.cols === fitting.cols && fits.rows === fitting.rows))
      return
    fitting = fits
    options.onResize(fits.cols, fits.rows)
  }
  const observer = new ResizeObserver(apply)
  observer.observe(host)
  apply()

  let disposed = false
  return {
    write: (text, replayed = false) => {
      if (disposed) return
      // xterm parses a write later, and each one in its turn.
      terminal.write('', () => {
        replaying = replayed
      })
      terminal.write(text, () => {
        replaying = false
      })
    },
    setGrid: (next) => {
      if (disposed) return
      grid = next
      apply()
    },
    focus: () => {
      if (!disposed) terminal.focus()
    },
    press: (key) => {
      if (disposed) return
      const { applicationCursorKeysMode } = terminal.modes
      terminal.input(xtermKey(key, applicationCursorKeysMode))
    },
    commit: () => {
      const word = composed
      if (disposed || word === '') return
      // Leaving the field ends the composition, and xterm empties the field
      // before it reads the word: it is sent from here.
      terminal.blur()
      terminal.focus()
      terminal.input(word)
    },
    paste: (text) => {
      if (!disposed) terminal.paste(text)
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
    getSelection: () => (disposed ? '' : terminal.getSelection()),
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
      scrolled.dispose()
      selected.dispose()
      terminal.dispose()
    },
  }
}
