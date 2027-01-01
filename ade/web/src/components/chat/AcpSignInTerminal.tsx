import { FitAddon } from '@xterm/addon-fit'
import { WebLinksAddon } from '@xterm/addon-web-links'
import { Terminal } from '@xterm/xterm'
import '@xterm/xterm/css/xterm.css'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Input } from '@/components/shadcn/input'
import { DESKTOP_POINTER_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import * as W from '@/lib/acp-sign-in-words'
import {
  type AcpTerminalOutput,
  sendAcpSignInInput,
  webLink,
} from '@/lib/backend/acp-sign-in'
import { copyTextToClipboard } from '@/lib/clipboard'
import { useActionSize } from './ChatSheet'

export interface TerminalReader {
  /** The position after the last byte shown. */
  offset(): number
  /** With the size and owner its answer had. */
  take(output: AcpTerminalOutput, grid: Grid): void
}

/**
 * At most 3 bytes of UTF-8 each, so a slice stays under the worker's
 * 65 536 bytes per `input`.
 */
const SLICE = 16_384

type Size = { cols: number; rows: number }
type Grid = Size & { owner: string | null }

const same = (a: Size | null | undefined, b: Size) =>
  a?.cols === b.cols && a?.rows === b.rows

/**
 * The form of what xterm answers to a query in what it writes: CSI ending in
 * c, n, R or $y (DA, status, cursor position, DECRQM), DCS (DECRQSS) and OSC
 * (colours). Also CSI I and CSI O, its focus reports: a program that asks for
 * them would else give the terminal to the window the person leaves. Modified
 * F3 has the form of a cursor position report.
 */
const ANSWER =
  // biome-ignore lint/suspicious/noControlCharactersInRegex: escape sequences
  /^(?:\x1b\[[?>]?[\d;]*(?:[cnRIO]|\$y)|\x1bP[\s\S]*?\x1b\\|\x1b\][\s\S]*?(?:\x07|\x1b\\))+$/

/**
 * The terminal of a sign-in's command, in the sign-in window. It draws at
 * the worker's size. The window that owns the terminal sets the size and
 * answers the program's queries; a window takes it when the person comes to
 * it. It types through one `input` call at a time and never opens a link
 * without a tap on the row it shows under the terminal.
 */
export default function AcpSignInTerminal({
  id,
  name,
  cols,
  rows,
  live,
  first,
  me,
  owner,
  onReader,
  onLeave,
}: {
  id: string
  /** The agent's, for the label. */
  name: string
  cols: number
  rows: number
  /** False once the command ended: nothing is sent any more. */
  live: boolean
  /** This window saw the sign-in begin, so all its output is new to it. */
  first: boolean
  /** This window, as `owner` names it. */
  me: string
  /** The window that owns the terminal, as the worker last said. */
  owner: string | null
  onReader: (reader: TerminalReader | null) => void
  /** F6: the focus leaves the terminal. */
  onLeave: () => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const term = useRef<Terminal | null>(null)
  const type = useRef<(data: string) => void>(() => {})
  const sync = useRef<(grid: Grid) => void>(() => {})
  /** Read by the handlers xterm keeps, which outlive a render. */
  const now = useRef({ cols, rows, live, first, owner, onLeave, onReader })
  now.current = { cols, rows, live, first, owner, onLeave, onReader }
  const touch = !useMediaQuery(DESKTOP_POINTER_QUERY)
  const [link, setLink] = useState<URL | null>(null)
  const [copied, setCopied] = useState<string | null>(null)
  const [text, setText] = useState('')

  // biome-ignore lint/correctness/useExhaustiveDependencies: one terminal for the sign-in; what changes is read from `now`
  useEffect(() => {
    const el = box.current
    if (!el) return
    const showLink = (_event: MouseEvent, uri: string) => setLink(webLink(uri))
    // xterm paints on its own: it gets the colours and size of the box's tokens.
    const style = getComputedStyle(el)
    const t = new Terminal({
      cols: now.current.cols,
      rows: now.current.rows,
      screenReaderMode: true,
      fontSize: Number.parseFloat(style.fontSize),
      fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
      theme: {
        background: style.backgroundColor,
        foreground: style.color,
        cursor: style.color,
      },
      scrollback: 2_000,
      disableStdin: !now.current.live,
      linkHandler: { activate: showLink },
    })
    const fit = new FitAddon()
    t.loadAddon(fit)
    t.loadAddon(new WebLinksAddon(showLink))
    t.open(el)
    term.current = t
    // xterm's live region speaks wherever the focus is: a spinner redrawn
    // with \r would talk over the window without end.
    const region = el.querySelector('.live-region')
    region?.setAttribute('aria-live', 'off')

    let offset = 0
    let sending = false
    let typed = ''
    let size: Size | null = null
    /** The next input takes the terminal for this window. */
    let taking = false
    let owner = now.current.owner
    const mine = () => owner === me
    /** The last size this window sent, until the worker shows it. */
    let asked: Size | null = null
    /** The next output is from before this window opened. */
    let kept = !now.current.first
    /** Writes of kept output that xterm has not parsed yet. */
    let quiet = 0

    const want = (): Size | null => {
      const p = fit.proposeDimensions()
      return p && Number.isFinite(p.cols) && Number.isFinite(p.rows)
        ? { cols: p.cols, rows: p.rows }
        : null
    }
    const pump = () => {
      if (sending || !now.current.live) return
      if (mine()) taking = false
      if (!typed && !size && !taking) return
      let n = Math.min(typed.length, SLICE)
      const last = typed.charCodeAt(n - 1)
      if (n < typed.length && last >= 0xd800 && last <= 0xdbff) n--
      const data = typed.slice(0, n)
      typed = typed.slice(n)
      const sized = size
      const input = {
        ...(data ? { data } : {}),
        ...sized,
        ...(taking ? { owner: me } : {}),
      }
      size = null
      taking = false
      sending = true
      // A failed call is not sent again: what it typed may have arrived.
      // Its size goes with the next one.
      void sendAcpSignInInput(id, input)
        .catch(() => {
          if (sized && same(asked, sized)) asked = null
        })
        .finally(() => {
          sending = false
          pump()
        })
    }
    /** This window's size, when the worker has another and it was not asked for yet. */
    const ask = () => {
      const w = want()
      if (w && !same(w, t) && !same(asked, w)) size = asked = w
    }
    /** The person came to this window: it takes the terminal. */
    const claim = () => {
      if (!mine()) taking = true
      ask()
      pump()
    }
    type.current = (data) => {
      typed += data
      claim()
    }
    const boxChanged = () => {
      if (!mine()) return
      ask()
      pump()
    }
    /** The worker's size and owner. */
    sync.current = (grid) => {
      if (!same(t, grid)) t.resize(grid.cols, grid.rows)
      if (same(asked, grid)) asked = null
      if (grid.owner !== owner) {
        owner = grid.owner
        // The other window sets the size now, also in place of one that waits here.
        if (!mine() && !taking) {
          if (size && same(asked, size)) size = null
          asked = null
        }
      }
      // It became the owner, or its box differs from what the worker has.
      if (mine()) ask()
      pump()
    }

    const entered = () => {
      // xterm's own report came before the claim and was not sent.
      if (!mine() && t.modes.sendFocusMode) typed += '\x1b[I'
      claim()
      if (!region) return
      region.textContent = ''
      // Polite: an assertive region cuts off what a spinner sits under.
      region.setAttribute('aria-live', 'polite')
    }
    const left = () => region?.setAttribute('aria-live', 'off')
    const visible = () => {
      if (document.visibilityState === 'visible') claim()
    }
    el.addEventListener('focusin', entered)
    el.addEventListener('focusout', left)
    document.addEventListener('visibilitychange', visible)

    t.attachCustomKeyEventHandler((e) => {
      if (e.key === 'F6') {
        e.preventDefault()
        if (e.type === 'keydown') now.current.onLeave()
        return false
      }
      // Ended: Escape and Tab belong to the window again.
      if (!now.current.live) return false
      // Else the browser moves the focus as well.
      if (e.key === 'Tab' && e.shiftKey) e.preventDefault()
      return true
    })
    // Only the owner answers queries, and not for old output: else every window
    // types its answers. A modified F3 in another window is lost with them.
    const data = t.onData((d) => {
      if (!ANSWER.test(d) || (mine() && !quiet)) type.current(d)
    })
    const observer = new ResizeObserver(boxChanged)
    observer.observe(el)
    // No claim: the worker named the window that was opened last, before the
    // program asked anything. A second claim here lets two windows answer.
    boxChanged()

    now.current.onReader({
      offset: () => offset,
      take(output, grid) {
        const end = output.start + output.bytes.length
        const gap = output.start > offset
        const old = gap || kept
        kept = false
        // Output was dropped: ask the program to repaint, with no claim.
        if (gap) size ??= { cols: grid.cols, rows: grid.rows }
        // xterm parses a write later: a repaint must land in the new grid.
        sync.current(grid)
        if (end <= offset) return
        if (gap) t.reset()
        if (old) quiet++
        t.write(
          output.bytes.subarray(Math.max(0, offset - output.start)),
          () => {
            if (old) quiet--
          },
        )
        offset = end
      },
    })
    return () => {
      now.current.onReader(null)
      observer.disconnect()
      el.removeEventListener('focusin', entered)
      el.removeEventListener('focusout', left)
      document.removeEventListener('visibilitychange', visible)
      data.dispose()
      t.dispose()
      term.current = null
      type.current = () => {}
      sync.current = () => {}
      // What was typed still goes out after the call in flight, and only that.
      taking = false
      size = null
    }
  }, [])

  // Before the next answer can come: a late one would put an older size back.
  useLayoutEffect(
    () => sync.current({ cols, rows, owner }),
    [cols, rows, owner],
  )

  useEffect(() => {
    if (term.current) term.current.options.disableStdin = !live
  }, [live])

  const actionSize = useActionSize()
  const appCursor = () => term.current?.modes.applicationCursorKeysMode
  const keys: [string, () => string][] = [
    ['Esc', () => '\x1b'],
    ['Tab', () => '\t'],
    ['↑', () => (appCursor() ? '\x1bOA' : '\x1b[A')],
    ['↓', () => (appCursor() ? '\x1bOB' : '\x1b[B')],
    ['Enter', () => '\r'],
  ]
  const send = () => {
    if (text) term.current?.paste(text)
    setText('')
  }

  return (
    <div className="flex flex-1 flex-col gap-2">
      {/* Sized by the window, not by xterm's rows, and never below a few rows: what is under it stays clear. */}
      {/* biome-ignore lint/a11y/useSemanticElements: xterm draws into it, and a fieldset is a form control group */}
      <div
        ref={box}
        role="group"
        aria-label={W.terminalLabel(name)}
        // tracking-normal: xterm measures its letters with the body's negative
        // letter-spacing and cuts the last column of a full row.
        className="min-h-24 flex-1 overflow-auto rounded-lg border border-edge bg-terminal text-xs tracking-normal text-terminal-ink contain-size"
      />
      {link ? (
        <div className="flex flex-col gap-2.5 rounded-lg border border-edge bg-card p-3">
          <span className="line-clamp-2 font-mono text-xs break-all text-ink-faint">
            {link.href}
          </span>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size={actionSize}
              className="min-w-0 flex-1"
              nativeButton={false}
              render={
                <a href={link.href} target="_blank" rel="noopener noreferrer" />
              }
            >
              <span className="truncate">{W.open(link.host)}</span>
            </Button>
            <Button
              size={actionSize}
              variant="secondary"
              onClick={() => {
                const href = link.href
                void copyTextToClipboard(href).then((ok) => {
                  if (ok) setCopied(href)
                })
              }}
            >
              {copied === link.href ? W.LINK_COPIED : W.COPY_LINK}
            </Button>
            <Button
              size={actionSize}
              variant="quiet"
              onClick={() => setLink(null)}
            >
              {W.NOT_NOW}
            </Button>
          </div>
        </div>
      ) : null}
      {!touch ? (
        <p className="text-xs text-ink-faint">{W.LEAVE_TERMINAL}</p>
      ) : live ? (
        <div className="flex flex-col gap-2">
          <form
            className="flex items-center gap-2"
            onSubmit={(e) => {
              e.preventDefault()
              send()
            }}
          >
            <Input
              className="h-control-touch"
              aria-label={W.TYPE_HERE}
              placeholder={W.TYPE_HERE}
              autoComplete="off"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              value={text}
              onChange={(e) => setText(e.target.value)}
            />
            <Button type="submit" size="touch" variant="secondary">
              {W.SEND}
            </Button>
          </form>
          <div className="grid grid-cols-5 gap-2">
            {keys.map(([label, sequence]) => (
              <Button
                key={label}
                size="touch"
                variant="secondary"
                // The phone's keyboard stays up.
                onPointerDown={(e) => e.preventDefault()}
                onClick={() => type.current(sequence())}
              >
                {label}
              </Button>
            ))}
          </div>
        </div>
      ) : null}
    </div>
  )
}
