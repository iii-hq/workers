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

export interface TerminalReader {
  /** The position after the last byte shown. */
  offset(): number
  /** With the size its answer had. */
  take(output: AcpTerminalOutput, cols: number, rows: number): void
}

/**
 * At most 3 bytes of UTF-8 each, so a slice stays under the worker's
 * 65 536 bytes per `input`.
 */
const SLICE = 16_384

/** One palette, dark, whatever the theme: a command paints for a dark terminal. */
const THEME = {
  background: '#1a1b1e',
  foreground: '#e6e6e6',
  cursor: '#e6e6e6',
}

type Size = { cols: number; rows: number }

const same = (a: Size | null | undefined, b: Size) =>
  a?.cols === b.cols && a?.rows === b.rows

/**
 * The form of what xterm answers to a query in what it writes: CSI ending in
 * c, n, R or $y (DA, status, cursor position, DECRQM), DCS (DECRQSS) and OSC
 * (colours). Modified F3 has the form of a cursor position report.
 */
const ANSWER =
  // biome-ignore lint/suspicious/noControlCharactersInRegex: escape sequences
  /^(?:\x1b\[[?>]?[\d;]*(?:[cnR]|\$y)|\x1bP[\s\S]*?\x1b\\|\x1b\][\s\S]*?(?:\x07|\x1b\\))+$/

/**
 * The terminal of a sign-in's command, in the sign-in window. It draws at
 * the worker's size and sends its own only when its device should set it;
 * it types through one `input` call at a time and never opens a link
 * without a tap on the row it shows under the terminal.
 */
export default function AcpSignInTerminal({
  id,
  name,
  cols,
  rows,
  live,
  first,
  onReader,
  onLeave,
}: {
  id: string
  /** The agent's, for the label. */
  name: string
  cols: number
  rows: number
  /** False once the command ended: nothing is typed any more. */
  live: boolean
  /** This window saw the sign-in begin, so it answers the program from the start. */
  first: boolean
  onReader: (reader: TerminalReader | null) => void
  /** F6: the focus leaves the terminal. */
  onLeave: () => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const term = useRef<Terminal | null>(null)
  const type = useRef<(data: string) => void>(() => {})
  const resize = useRef<(size: Size) => void>(() => {})
  /** Read by the handlers xterm keeps, which outlive a render. */
  const now = useRef({ cols, rows, live, onLeave, onReader })
  now.current = { cols, rows, live, onLeave, onReader }
  const touch = !useMediaQuery(DESKTOP_POINTER_QUERY)
  const [link, setLink] = useState<URL | null>(null)
  const [copied, setCopied] = useState<string | null>(null)
  const [text, setText] = useState('')

  // biome-ignore lint/correctness/useExhaustiveDependencies: one terminal for the sign-in; what changes is read from `now`
  useEffect(() => {
    const el = box.current
    if (!el) return
    const showLink = (_event: MouseEvent, uri: string) => setLink(webLink(uri))
    const t = new Terminal({
      cols: now.current.cols,
      rows: now.current.rows,
      screenReaderMode: true,
      fontSize: 12,
      fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace',
      theme: THEME,
      scrollback: 2_000,
      disableStdin: !now.current.live,
      linkHandler: { activate: showLink },
    })
    const fit = new FitAddon()
    t.loadAddon(fit)
    t.loadAddon(new WebLinksAddon(showLink))
    t.open(el)
    term.current = t
    // xterm's live region is assertive and speaks wherever the focus is: a
    // spinner redrawn with \r would talk over the window without end.
    const region = el.querySelector('.live-region')
    region?.setAttribute('aria-live', 'off')

    let offset = 0
    let sending = false
    let typed = ''
    let size: Size | null = null
    /** This window sets the size: the person opened it, or came to it, last. */
    let owner = true
    /** It answers the program's queries: from when the others know its size. */
    let answers = first
    /** The next output is from before this window opened. */
    let kept = !first
    /** Writes of kept output that xterm has not parsed yet. */
    let quiet = 0
    /** The sizes this window sent that the worker has not shown yet, oldest first. */
    const sent: Size[] = []

    const entered = () => {
      owner = answers = true
      if (!region) return
      region.textContent = ''
      region.setAttribute('aria-live', 'assertive')
    }
    const left = () => region?.setAttribute('aria-live', 'off')
    el.addEventListener('focusin', entered)
    el.addEventListener('focusout', left)

    const want = (): Size | null => {
      const p = fit.proposeDimensions()
      return p && Number.isFinite(p.cols) && Number.isFinite(p.rows)
        ? { cols: p.cols, rows: p.rows }
        : null
    }
    const pump = () => {
      if (sending || (!typed && !size)) return
      let n = Math.min(typed.length, SLICE)
      const last = typed.charCodeAt(n - 1)
      if (n < typed.length && last >= 0xd800 && last <= 0xdbff) n--
      const data = typed.slice(0, n)
      typed = typed.slice(n)
      const input = { ...(data ? { data } : {}), ...size }
      size = null
      sending = true
      // A failed call is not sent again: it may have arrived.
      void sendAcpSignInInput(id, input)
        .catch(() => undefined)
        .finally(() => {
          sending = false
          pump()
        })
    }
    /** This window's size, when the worker has another and it was not sent yet. */
    const wanted = (): Size | null => {
      const w = want()
      return w && !same(w, t) && !same(sent.at(-1), w) ? w : null
    }
    type.current = (data) => {
      const w = wanted()
      if (w) {
        size = w
        sent.push(w)
      }
      owner = answers = true
      typed += data
      pump()
    }
    const boxChanged = () => {
      const w = wanted()
      if (!owner || !w) return
      size = w
      sent.push(w)
      pump()
    }
    /** The worker's size; another device set it if it is not the one we sent. */
    resize.current = (s: Size) => {
      if (t.cols === s.cols && t.rows === s.rows) return
      t.resize(s.cols, s.rows)
      // The worker takes sizes in the order sent: the ones before s are done.
      const i = sent.findIndex((m) => same(m, s))
      if (i >= 0) {
        sent.splice(0, i + 1)
        answers = true
        // The box may have changed back meanwhile, to the size xterm had.
        boxChanged()
        return
      }
      owner = answers = false
      sent.length = 0
    }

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
    // Only the window the person came to last answers queries, and not for old
    // output: else every window types its answers. A modified F3 in another
    // window is lost with them.
    const data = t.onData((d) => {
      if (!ANSWER.test(d) || (answers && !quiet)) type.current(d)
    })
    const observer = new ResizeObserver(boxChanged)
    observer.observe(el)
    boxChanged()

    now.current.onReader({
      offset: () => offset,
      take(output, c, r) {
        // xterm parses a write later: a repaint must land in the new grid.
        resize.current({ cols: c, rows: r })
        const end = output.start + output.bytes.length
        const gap = output.start > offset
        const old = gap || kept
        kept = false
        if (end <= offset) return
        // Output was dropped: start clean and ask the program to repaint.
        if (gap) t.reset()
        if (old) quiet++
        t.write(
          output.bytes.subarray(Math.max(0, offset - output.start)),
          () => {
            if (old) quiet--
          },
        )
        if (gap) {
          size ??= { cols: c, rows: r }
          pump()
        }
        offset = end
      },
    })
    return () => {
      now.current.onReader(null)
      observer.disconnect()
      el.removeEventListener('focusin', entered)
      el.removeEventListener('focusout', left)
      data.dispose()
      t.dispose()
      term.current = null
      type.current = () => {}
      resize.current = () => {}
    }
  }, [])

  // Before the next answer can come: a late one would put an older size back.
  useLayoutEffect(() => resize.current({ cols, rows }), [cols, rows])

  useEffect(() => {
    if (term.current) term.current.options.disableStdin = !live
  }, [live])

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
        className="min-h-24 flex-1 overflow-auto rounded-md tracking-normal contain-size"
      />
      {link ? (
        <div className="flex flex-col gap-2 rounded-md border border-edge bg-panel-raised p-3">
          <span className="font-mono text-xs break-all text-ink">
            {link.href}
          </span>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              nativeButton={false}
              render={
                <a href={link.href} target="_blank" rel="noopener noreferrer" />
              }
            >
              {W.open(link.host)}
            </Button>
            <Button
              size="sm"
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
            <Button size="sm" variant="secondary" onClick={() => setLink(null)}>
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
              aria-label={W.TYPE_HERE}
              placeholder={W.TYPE_HERE}
              autoComplete="off"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              value={text}
              onChange={(e) => setText(e.target.value)}
            />
            <Button type="submit" variant="secondary">
              {W.SEND}
            </Button>
          </form>
          <div className="flex flex-wrap gap-2">
            {keys.map(([label, sequence]) => (
              <Button
                key={label}
                size="sm"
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
