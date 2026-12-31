/**
 * MessageField (catalogue 13; catalog.json › field): a transparent textarea over the same text drawn with its look. The
 * drawing gives the height, so the field grows by itself, and what holds both scrolls. What the script is told, and what
 * a write, a look and a key do, are the SDK's own rules (`@iii-dev/native-ui/field`).
 */

import { changeOf, clipIs, keyDoes, LINE, LOOKS, MAX_CHARS, type Run, sizeOf } from '@iii-dev/native-ui/field'
import { type Asked, badAccept } from '@iii-dev/native-ui/files'
import {
  type ClipboardEvent,
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { Json } from '../host/catalog'
import { common, paddingCss, useHost } from './core'
import { useFieldFocus } from './inputs'
import type { NodeComponent, NodeProps } from './node'

const [CODE, NAME] = [LOOKS.indexOf('code'), LOOKS.indexOf('name')]

interface Piece {
  from: number
  text: string
  className: string
  /** The fill behind it, and whether it begins and ends here. */
  fill?: 'code' | 'name'
  starts?: boolean
  ends?: boolean
}

/** The text cut where a run begins or ends, each piece with all that lies over it. */
export function piecesOf(text: string, runs: readonly Run[]): Piece[] {
  const cuts = [...new Set([0, text.length, ...runs.flatMap((run) => run.slice(0, 2))])].sort((a, b) => a - b)
  return cuts.slice(0, -1).map((from, i) => {
    const to = cuts[i + 1]
    const over = runs.filter((run) => run[0] <= from && to <= run[1])
    const filled = over.find((run) => run[2] === NAME) ?? over.find((run) => run[2] === CODE)
    return {
      from,
      text: text.slice(from, to),
      className: [...new Set(over.map((run) => `nui-msg-${LOOKS[run[2]]}`))].join(' '),
      ...(filled && {
        fill: filled[2] === NAME ? ('name' as const) : ('code' as const),
        starts: filled[0] === from,
        ends: filled[1] === to,
      }),
    }
  })
}

/** What is above and below the text, of a padding as it came. */
function above(padding: Json): [number, number] {
  if (typeof padding === 'number') return [padding, padding]
  if (!Array.isArray(padding)) return [0, 0]
  const [top, second, bottom] = padding as number[]
  return padding.length === 4 ? [top, bottom] : [top, padding.length === 2 ? top : (second ?? 0)]
}

/** Puts `text` in the textarea as one change of what is new in it, so that undo takes it back in one step. */
function writeInto(el: HTMLTextAreaElement, text: string): void {
  const change = changeOf(el.value, text)
  if (!change) return
  if (document.activeElement === el && typeof document.execCommand === 'function') {
    el.setSelectionRange(change.at, change.at + change.gone)
    document.execCommand(change.come ? 'insertText' : 'delete', false, change.come)
  }
  if (el.value !== text) el.value = text
}

/** A touch screen's keyboard: a browser doesn't say which keyboard a key is of. */
const onScreen = () => typeof matchMedia === 'function' && matchMedia('(hover: none) and (pointer: coarse)').matches

function MessageField({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const { node } = p
  const { id } = node
  const field = node.field
  const area = useRef<HTMLTextAreaElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const drawn = useRef<HTMLDivElement>(null)
  /** The host writes in the textarea, or takes the focus from it for a moment: what the browser says of it is no act of the person. */
  const quiet = useRef(false)
  const composing = useRef(false)
  const pressed = useRef(false)
  const [over, setOver] = useState(false)
  const enabled = p.bool('enabled')
  const text = field?.text ?? ''
  const caret = field?.caret ?? [0, 0]
  const placeholder = p.str('placeholder') ?? undefined
  const [first] = useState(text)
  const pieces = useMemo(() => piecesOf(text, field?.runs ?? []), [text, field?.runs])

  useFieldFocus(id, p.bool('autofocus'), area)

  /** Puts the browser's caret where the field's is. Only with the focus: Safari gives it with a selection. */
  const place = () => {
    const el = area.current
    const [from, to] = field?.caret ?? [0, 0]
    if (el && (el.selectionStart !== from || el.selectionEnd !== to)) el.setSelectionRange(from, to)
  }

  // The rules' text and caret are the ones that are right; but the browser has its own while it composes.
  useLayoutEffect(() => {
    const el = area.current
    if (!el || !field) return
    quiet.current = true
    if (composing.current && !field.composing) {
      // Something else was pressed: what stands there is kept, and the browser's own composing ends.
      composing.current = false
      el.blur()
      el.focus({ preventScroll: true })
    }
    if (!composing.current) {
      if (el.value !== field.text) writeInto(el, field.text)
      if (document.activeElement === el) place()
    }
    quiet.current = false
  })

  // The caret is in view after an edit and after a write.
  // biome-ignore lint/correctness/useExhaustiveDependencies: they say when, not with what.
  useEffect(() => {
    reveal(scroller.current, drawn.current, field?.caret[1] ?? 0)
  }, [text, node.writes])

  // Files are dropped on the innermost Card around it as on the field.
  const drags = useRef<{ takes: boolean; came: (data: DataTransfer, drop: boolean) => boolean }>(null)
  useEffect(() => {
    const el = scroller.current
    const box = el?.closest<HTMLElement>('.nui-card') ?? el
    if (!box) return
    const brings = (e: DragEvent) =>
      drags.current?.takes === true && [...(e.dataTransfer?.types ?? [])].includes('Files')
    const onOver = (e: DragEvent) => {
      if (!brings(e)) return
      // Without it a browser takes no drop.
      e.preventDefault()
      setOver(true)
    }
    const onLeave = (e: DragEvent) => {
      if (!box.contains(e.relatedTarget as Node | null)) setOver(false)
    }
    const onDrop = (e: DragEvent) => {
      setOver(false)
      if (e.dataTransfer && drags.current?.came(e.dataTransfer, true)) e.preventDefault()
    }
    box.addEventListener('dragenter', onOver)
    box.addEventListener('dragover', onOver)
    box.addEventListener('dragleave', onLeave)
    box.addEventListener('drop', onDrop)
    return () => {
      box.removeEventListener('dragenter', onOver)
      box.removeEventListener('dragover', onOver)
      box.removeEventListener('dragleave', onLeave)
      box.removeEventListener('drop', onDrop)
    }
  }, [])

  if (!field) return null
  const asked = p.raw('takesFiles') as boolean | (Asked & { preview?: boolean }) | null
  const options = asked === true ? {} : asked || null
  const hears = (event: string) => host.subscribed(id, event)
  const takes = enabled && options !== null && hears('drop') && badAccept(options.accept) === null

  const edited = () => {
    const el = area.current
    if (!el || quiet.current) return
    host.inField(id, (f) => f.edit(el.value, [el.selectionStart, el.selectionEnd]))
  }
  const type = (come: string) => host.inField(id, (f) => f.type(come))
  const onKeyDown = (e: KeyboardEvent) => {
    const does = keyDoes(
      {
        key: e.key.toLowerCase(),
        shift: e.shiftKey,
        alt: e.altKey,
        mod: e.ctrlKey || e.metaKey,
        repeat: e.repeat,
        screen: onScreen(),
        composing: e.nativeEvent.isComposing || e.keyCode === 229,
      },
      { keys: p.raw('keys') as string[] | null, hears: hears('shortcut'), sends: hears('submit') },
    )
    if (does === 'system') return
    e.preventDefault()
    e.stopPropagation()
    if (does === 'line') type('\n')
    else if (does === 'key') host.emit(id, 'shortcut', [e.key.toLowerCase()])
    else if (does === 'send') host.emit(id, 'submit', [field.text])
  }
  /** Whether what is pasted or dropped was files that the field takes. */
  const came = (data: DataTransfer, drop: boolean): boolean => {
    const files = [...data.files]
    if (!options || clipIs({ text: data.getData('text/plain'), files }, { takes, drop }) !== 'files') return false
    void host.filesInto(id, options, files)
    return true
  }
  const onPaste = (e: ClipboardEvent) => {
    if (came(e.clipboardData, false)) e.preventDefault()
  }
  drags.current = { takes, came }

  const raw = p.raw('padding')
  const own = p.num('height') !== null || (p.num('weight') ?? 0) > 0
  const most = sizeOf(Number.POSITIVE_INFINITY, { maxLines: p.num('maxLines') ?? undefined, padding: above(raw) })
  const attrs = common(p, parent, 'nui-msg nui-stretch', own ? {} : { maxHeight: most.height }, { padding: false })
  const inside = { padding: paddingCss(raw) }
  return (
    <div
      {...attrs}
      ref={scroller}
      aria-label={undefined}
      data-disabled={!enabled || undefined}
      data-over={over || undefined}
    >
      <div className="nui-msg-stage">
        <div className="nui-msg-text nui-msg-drawn" style={inside} ref={drawn} aria-hidden="true">
          {pieces.map((piece) => (
            <span
              key={piece.from}
              className={piece.className || undefined}
              data-fill={piece.fill}
              data-starts={piece.starts || undefined}
              data-ends={piece.ends || undefined}
            >
              {piece.text}
            </span>
          ))}
          {/* The empty line after a line break at the end, and the one of no text. */}
          {'\u200b'}
        </div>
        {text === '' && placeholder ? (
          <div className="nui-msg-text nui-msg-placeholder" style={inside} aria-hidden="true">
            <span>{placeholder}</span>
          </div>
        ) : null}
        <textarea
          ref={area}
          className="nui-msg-text nui-msg-area"
          style={inside}
          defaultValue={first}
          rows={1}
          maxLength={MAX_CHARS}
          disabled={!enabled}
          placeholder={placeholder}
          aria-label={attrs['aria-label'] ?? placeholder}
          enterKeyHint="enter"
          onInput={edited}
          onSelect={() => {
            const el = area.current
            if (!el || quiet.current || composing.current) return
            // The browser tells of an edit's caret before the edit, now and then: the edit says it itself.
            if (el.value === field.text) host.inField(id, (f) => f.select(el.selectionStart, el.selectionEnd))
          }}
          onKeyDown={onKeyDown}
          onPaste={onPaste}
          onCompositionStart={() => {
            composing.current = true
            field.composing = [...caret] as [number, number]
          }}
          onCompositionEnd={() => {
            if (!composing.current) return
            composing.current = false
            edited()
            host.inField(id, (f) => f.composed())
          }}
          onPointerDown={() => {
            pressed.current = true
          }}
          onFocus={() => {
            if (quiet.current) return
            // A press puts the caret itself.
            if (!pressed.current) place()
            host.emit(id, 'focus', [true])
          }}
          onBlur={() => {
            if (quiet.current) return
            pressed.current = false
            host.emit(id, 'focus', [false])
          }}
        />
      </div>
    </div>
  )
}

/** Scrolls no further than it takes to see the line of `at`, whole (field.lines). */
function reveal(scroller: HTMLElement | null, drawn: HTMLElement | null, at: number): void {
  if (!scroller || !drawn || scroller.scrollHeight <= scroller.clientHeight) return
  let left = at
  for (const span of drawn.childNodes) {
    const letters = span.nodeType === Node.TEXT_NODE ? span : span.firstChild
    const length = letters?.textContent?.length ?? 0
    // After a line break it is on the next line, which the piece after this one begins.
    const here = left < length || (left === length && !letters?.textContent?.endsWith('\n'))
    if (letters && (here || span === drawn.lastChild)) {
      const range = document.createRange()
      range.setStart(letters, Math.min(left, length))
      range.collapse(true)
      const line = range.getClientRects?.()[0]
      if (!line) return
      // Where the line begins and ends in all that scrolls; the first and the last have the padding with them.
      const middle = line.top + line.height / 2 - scroller.getBoundingClientRect().top + scroller.scrollTop
      const [begins, ends] = [middle - LINE / 2, middle + LINE / 2]
      const { paddingTop, paddingBottom } = getComputedStyle(drawn)
      const { scrollHeight, clientHeight } = scroller
      const from = begins < Number.parseFloat(paddingTop) + 1 ? 0 : begins
      const to = ends > scrollHeight - Number.parseFloat(paddingBottom) - 1 ? scrollHeight : ends
      if (from < scroller.scrollTop) scroller.scrollTop = from
      else if (to > scroller.scrollTop + clientHeight) scroller.scrollTop = to - clientHeight
      return
    }
    left -= length
  }
}

export const FIELD_COMPONENTS: Record<string, NodeComponent> = { MessageField }
