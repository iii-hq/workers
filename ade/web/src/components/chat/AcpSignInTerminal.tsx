import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Input } from '@/components/shadcn/input'
import { ErrorBoundary } from '@/components/ui/ErrorBoundary'
import {
  SharedTerminal,
  type SharedTerminalHandle,
} from '@/components/ui/terminal'
import type { TerminalKey } from '@/components/ui/terminal/touch-keys'
import { DESKTOP_POINTER_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import * as W from '@/lib/acp-sign-in-words'
import { stripAnsi } from '@/lib/ansi'
import {
  type AcpTerminalOutput,
  sendAcpSignInInput,
  webLink,
} from '@/lib/backend/acp-sign-in'
import { copyTextToClipboard } from '@/lib/clipboard'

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

/** New output is read out together after this, and at most so much of it. */
const SPEAK_MS = 500
const SPOKEN = 2_000

type Size = { cols: number; rows: number }
type Grid = Size & { owner: string | null }

const same = (a: Size | null | undefined, b: Size) =>
  a?.cols === b.cols && a?.rows === b.rows

/** The terminal's report that it got or lost the focus, for a program that asks. */
const FOCUS_IN = '\x1b[I'
const FOCUS_OUT = '\x1b[O'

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
  const term = useRef<SharedTerminalHandle>(null)
  const reply = useRef((_: Uint8Array, _asked: boolean) => {})
  /** The grid that fits the window. */
  const fits = useRef<Size | null>(null)
  const fitted = useRef(() => {})
  const region = useRef<HTMLDivElement>(null)
  const sync = useRef<(grid: Grid) => void>(() => {})
  /** Read by handlers that outlive a render. */
  const now = useRef({ cols, rows, live, first, owner, onLeave, onReader })
  now.current = { cols, rows, live, first, owner, onLeave, onReader }
  const touch = !useMediaQuery(DESKTOP_POINTER_QUERY)
  const [link, setLink] = useState<URL | null>(null)
  const [copied, setCopied] = useState<string | null>(null)
  const [text, setText] = useState('')
  /** `text-xs` in pixels, which the terminal draws with. */
  const [fontSize] = useState(() => {
    const root = getComputedStyle(document.documentElement).fontSize
    return 0.75 * (Number.parseFloat(root) || 16)
  })

  // biome-ignore lint/correctness/useExhaustiveDependencies: one terminal for the sign-in; what changes is read from `now`
  useEffect(() => {
    const el = box.current
    const t = term.current
    if (!el || !t) return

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
    /** The size the terminal was last given: the worker's. */
    let drawn: Size = { cols: now.current.cols, rows: now.current.rows }
    /** The next output is from before this window opened. */
    let kept = !now.current.first
    t.resize(drawn.cols, drawn.rows)
    // An answer takes nothing: the window may have lost the terminal since.
    reply.current = (bytes, asked) => {
      if (!asked && !mine()) return
      typed += new TextDecoder().decode(bytes)
      pump()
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
      const w = fits.current
      if (w && !same(w, drawn) && !same(asked, w)) size = asked = { ...w }
    }
    /** The person came to this window: the next input takes the terminal. */
    const come = () => {
      if (!mine()) taking = true
      ask()
    }
    const claim = () => {
      come()
      pump()
    }
    const boxChanged = () => {
      if (!mine()) return
      ask()
      pump()
    }
    fitted.current = boxChanged
    /** The worker's size and owner. */
    sync.current = (grid) => {
      if (!same(drawn, grid)) {
        drawn = { cols: grid.cols, rows: grid.rows }
        t.resize(grid.cols, grid.rows)
      }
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

    const visible = () => {
      if (document.visibilityState === 'visible') claim()
    }
    // Before the terminal's own handler: its report of the focus goes along.
    el.addEventListener('focus', come, true)
    el.addEventListener('focusin', pump)
    document.addEventListener('visibilitychange', visible)

    /** Typed since something was last read out: a screen reader said it already. */
    let echo = ''
    const decoder = new TextDecoder()
    const off = t.onData((bytes) => {
      const data = decoder.decode(bytes, { stream: true })
      // A report never takes the terminal: a program that asks for it would else
      // give it to the window the person leaves.
      if (data === FOCUS_IN || data === FOCUS_OUT) {
        if (!mine() && !taking) return
        typed += data
        pump()
        return
      }
      typed += data
      echo = (echo + data).slice(-SPOKEN)
      claim()
    })

    // The terminal's text is there to be read, and says nothing when it changes.
    const spoken = new TextDecoder()
    let unspoken = ''
    let speaking = 0
    /** New output, for a screen reader, while the focus is in the terminal. */
    const speak = (bytes: Uint8Array) => {
      const heard = spoken.decode(bytes, { stream: true })
      if (!el.contains(document.activeElement)) return
      unspoken = (unspoken + heard).slice(-SPOKEN)
      if (speaking) return
      // Together, and not again: a spinner draws the same line without end.
      speaking = window.setTimeout(() => {
        speaking = 0
        const words = stripAnsi(unspoken).replace(/\s+/g, ' ').trim()
        unspoken = ''
        if (!words) return
        // On a slow line only a part of it is back yet.
        if (echo.startsWith(words)) {
          echo = echo.slice(words.length)
          return
        }
        echo = ''
        if (region.current) region.current.textContent = words
      }, SPEAK_MS)
    }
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
        // First the grid: a repaint must land in the new one.
        sync.current(grid)
        if (end <= offset) return
        if (gap) t.reset()
        const bytes = output.bytes.subarray(Math.max(0, offset - output.start))
        // Only the owner answers, else every window types its answers. The one
        // it has now: the terminal may still be loading, and draws this later.
        t.write(bytes, { replayed: old || !mine() })
        if (!old) speak(bytes)
        offset = end
      },
    })
    return () => {
      now.current.onReader(null)
      window.clearTimeout(speaking)
      el.removeEventListener('focus', come, true)
      el.removeEventListener('focusin', pump)
      document.removeEventListener('visibilitychange', visible)
      off()
      reply.current = () => {}
      fitted.current = () => {}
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

  const keys: [string, TerminalKey][] = [
    ['Esc', { key: 'Escape', code: 'Escape' }],
    ['Tab', { key: 'Tab', code: 'Tab' }],
    ['↑', { key: 'ArrowUp', code: 'ArrowUp' }],
    ['↓', { key: 'ArrowDown', code: 'ArrowDown' }],
    ['Enter', { key: 'Enter', code: 'Enter' }],
  ]
  const send = () => {
    if (!text || term.current?.paste(text)) setText('')
  }

  return (
    <div className="flex flex-1 flex-col gap-2">
      {/* Sized by the window, not by the terminal's rows, and never below a few rows: what is under it stays clear. */}
      {/* biome-ignore lint/a11y/useSemanticElements: the terminal draws into it, and a fieldset is a form control group */}
      <div
        ref={box}
        role="group"
        aria-label={W.terminalLabel(name)}
        className="min-h-24 flex-1 overflow-hidden rounded-md contain-size"
        onKeyDownCapture={(e) => {
          if (e.key !== 'F6') return
          e.preventDefault()
          e.stopPropagation()
          onLeave()
        }}
      >
        <ErrorBoundary
          fallback={() => (
            <p role="alert" className="text-sm text-alert">
              {W.TERMINAL_NOT_LOADED}
            </p>
          )}
        >
          <SharedTerminal
            ref={term}
            // The mark is drawn in the token's colour, which a light console has light.
            className="bg-terminal text-terminal-ink [--color-surface-active:color-mix(in_srgb,var(--color-terminal-ink)_25%,var(--color-terminal))]"
            fontSize={fontSize}
            onReply={(bytes, asked) => reply.current(bytes, asked)}
            onLink={(href) => setLink(webLink(href))}
            onResize={(cols, rows) => {
              fits.current = { cols, rows }
              fitted.current()
            }}
            readOnly={!live}
            // The window has a row of its own, also for a person who pastes below.
            touchKeys={false}
          />
        </ErrorBoundary>
      </div>
      {/* Polite: an assertive region cuts off what a spinner sits under. */}
      <div ref={region} aria-live="polite" className="sr-only" />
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
            {keys.map(([label, key]) => (
              <Button
                key={label}
                size="sm"
                variant="secondary"
                // The phone's keyboard stays up.
                onPointerDown={(e) => e.preventDefault()}
                onClick={() => term.current?.press(key)}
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
