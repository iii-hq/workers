/**
 * tmux's own xterm: what the page draws on where the console has no shared
 * terminal yet, or where that could not be drawn.
 */

import type { Host } from '@iii-dev/console-ui'
import { binaryStringToBytes } from '../lib/input-writer'
import { measurable, type ScreenOptions, type TmuxScreen } from './screen'

type XtermModule = typeof import('../../xterm')

/**
 * One palette, dark, whatever the console theme is: tmux and the agent
 * CLIs inside it paint with ANSI colors chosen for a dark terminal, and a
 * terminal emulator is allowed to be dark inside a light application.
 */
const TERMINAL_THEME = {
  background: '#141414',
  foreground: '#e6e6e6',
  cursor: '#e6e6e6',
  cursorAccent: '#141414',
  selectionBackground: '#3a3d41',
  black: '#484f58',
  red: '#ff7b72',
  green: '#3fb950',
  yellow: '#d29922',
  blue: '#58a6ff',
  magenta: '#bc8cff',
  cyan: '#39c5cf',
  white: '#b1bac4',
  brightBlack: '#6e7681',
  brightRed: '#ffa198',
  brightGreen: '#56d364',
  brightYellow: '#e3b341',
  brightBlue: '#79c0ff',
  brightMagenta: '#d2a8ff',
  brightCyan: '#56d4dd',
  brightWhite: '#f0f6fc',
}

let xtermLoad: Promise<XtermModule> | null = null

/**
 * The emulator ships as its own `module` asset (ui/xterm.ts) so a tab that
 * never opens this page never downloads it. A failed import clears the memo
 * so the next attempt imports again.
 */
export function loadXterm(host: Host): Promise<XtermModule> {
  if (!host.importModule) {
    return Promise.reject(new Error('this console predates lazy modules; update the ade worker'))
  }
  xtermLoad ??= host.importModule<XtermModule>('tmux/xterm.js').catch((error: unknown) => {
    xtermLoad = null
    throw error
  })
  return xtermLoad
}

export function xtermScreen(
  { Terminal, FitAddon, WebglAddon }: XtermModule,
  { container, fontSize, onInput: send, onResize }: ScreenOptions,
): TmuxScreen {
  const styles = window.getComputedStyle(container)
  // Geist Mono lacks powerline/box/Nerd Font glyphs (tofu); add symbol-capable fallbacks.
  const base = styles.getPropertyValue('--font-code').trim() || 'ui-monospace'
  const fontFamily = `${base}, "JetBrainsMono Nerd Font Mono", "MesloLGS NF", "Symbols Nerd Font Mono", "Cascadia Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, "DejaVu Sans Mono", monospace`
  const terminal = new Terminal({
    cursorBlink: true,
    fontFamily,
    fontSize,
    lineHeight: 1.15,
    scrollback: 2_000,
    theme: TERMINAL_THEME,
    allowProposedApi: false,
  })
  const fit = new FitAddon()
  terminal.loadAddon(fit)
  const hostNode = document.createElement('div')
  hostNode.className = 'tmux-xterm-host'
  container.appendChild(hostNode)
  terminal.open(hostNode)

  // The DOM renderer draws no custom glyphs: powerline / box / block
  // characters fall back to the font and show as tofu. WebGL draws them
  // itself; if it is unavailable or loses its context, DOM remains.
  try {
    const webgl = new WebglAddon()
    webgl.onContextLoss(() => webgl.dispose())
    terminal.loadAddon(webgl)
  } catch {
    // No WebGL2 here; the DOM renderer keeps working.
  }

  const onData = terminal.onData((data) => send(new TextEncoder().encode(data)))
  const onBinary = terminal.onBinary((data) => send(binaryStringToBytes(data)))

  const sized = terminal.onResize(({ cols, rows }) => onResize(cols, rows))

  let fitFrame = 0
  const fitNow = () => {
    if (!measurable(container)) return
    try {
      fit.fit()
    } catch {
      // Mid-teardown; the next observation fits again.
    }
  }
  const scheduleFit = () => {
    if (fitFrame) window.cancelAnimationFrame(fitFrame)
    fitFrame = window.requestAnimationFrame(() => {
      fitFrame = 0
      fitNow()
    })
  }
  const observer = new ResizeObserver(scheduleFit)
  observer.observe(container)

  // xterm scrolls on wheel only; map a vertical swipe to scrollback lines, or to
  // SGR wheel reports when tmux has mouse tracking on.
  let touchY: number | null = null
  let touchRem = 0
  const touchStart = (event: TouchEvent) => {
    touchY = event.touches.length === 1 ? (event.touches[0]?.clientY ?? null) : null
    touchRem = 0
  }
  const touchMove = (event: TouchEvent) => {
    if (touchY === null || event.touches.length !== 1) return
    const y = event.touches[0]?.clientY ?? touchY
    const cell = Math.max(8, container.getBoundingClientRect().height / Math.max(1, terminal.rows))
    touchRem += (touchY - y) / cell
    touchY = y
    const lines = Math.trunc(touchRem)
    if (lines === 0) return
    touchRem -= lines
    event.preventDefault()
    event.stopPropagation()
    if (terminal.modes.mouseTrackingMode !== 'none') {
      const code = lines < 0 ? 64 : 65
      const box = (container.querySelector('.xterm-screen') ?? container).getBoundingClientRect()
      const col = Math.min(terminal.cols, Math.max(1, Math.ceil(((event.touches[0]?.clientX ?? box.x) - box.x) / (box.width / terminal.cols))))
      const row = Math.min(terminal.rows, Math.max(1, Math.ceil((y - box.y) / (box.height / terminal.rows))))
      for (let i = 0; i < Math.abs(lines); i++) send(new TextEncoder().encode(`\x1b[<${code};${col};${row}M`))
    } else if (terminal.buffer.active.type === 'alternate') {
      // A full-screen app without mouse tracking has no scrollback to move;
      // like xterm's own wheel path, answer with cursor keys instead.
      const arrow = terminal.modes.applicationCursorKeysMode ? '\x1bO' : '\x1b['
      const key = `${arrow}${lines < 0 ? 'A' : 'B'}`
      for (let i = 0; i < Math.abs(lines); i++) send(new TextEncoder().encode(key))
    } else {
      terminal.scrollLines(lines)
    }
  }
  const touchEnd = () => {
    touchY = null
  }
  // Capture phase: xterm's inner elements get the touch after us, so
  // nothing they do (stopPropagation, their own gesture handling) can
  // starve this handler.
  container.addEventListener('touchstart', touchStart, { passive: true, capture: true })
  container.addEventListener('touchmove', touchMove, { passive: false, capture: true })
  container.addEventListener('touchend', touchEnd, { passive: true, capture: true })
  container.addEventListener('touchcancel', touchEnd, { passive: true, capture: true })

  fitNow()
  // The grid as it is, also where fitting changed nothing.
  onResize(terminal.cols, terminal.rows)

  return {
    get cols() {
      return terminal.cols
    },
    get rows() {
      return terminal.rows
    },
    async measured() {
      fitNow()
    },
    write: (bytes) => terminal.write(bytes),
    reset: () => terminal.reset(),
    focus: () => terminal.focus(),
    setFontSize(size) {
      terminal.options.fontSize = size
      fitNow()
    },
    dispose() {
      if (fitFrame) window.cancelAnimationFrame(fitFrame)
      container.removeEventListener('touchstart', touchStart, { capture: true })
      container.removeEventListener('touchmove', touchMove, { capture: true })
      container.removeEventListener('touchend', touchEnd, { capture: true })
      container.removeEventListener('touchcancel', touchEnd, { capture: true })
      observer.disconnect()
      sized.dispose()
      onBinary.dispose()
      onData.dispose()
      terminal.dispose()
      hostNode.remove()
    },
  }
}
