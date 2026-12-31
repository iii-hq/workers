/** A picture to draw on, with its toolbar: fills the box it is put in. */

import { type KeyboardEvent, useEffect, useRef, useState } from 'react'
import { TONE_NAMES, toneColor } from './colors'
import type { DrawControls } from './controls'
import { DrawTools } from './DrawTools'
import { type Drawing, drawingOf, readDrawing } from './drawing'
import { redo, removeMark, undo } from './history'
import { isMac, isWriting, markKeyAction } from './keys'
import { MarkLayer } from './MarkLayer'
import { type Mark, type MarkKind, needsNumber, newPin } from './marks'
import {
  closeOpen,
  editMark,
  openMark,
  putMark,
  putShape,
  putText,
  type Session,
  shiftMark,
  startSession,
  step,
} from './session'
import type { Point } from './stroke'
import { lineWidth } from './text'
import { type OpenPicture, usePicture } from './usePicture'

export interface DrawOnPictureProps {
  controls: DrawControls
  /** The original, never a painted one: a file, or an address the page may show. */
  picture: Blob | string
  /** The marks to go on with, read once, when the picture opens. */
  drawing?: Drawing | null
  /** With `false` there are no pins, no notes and no numbers, for a picture
   * that has to speak for itself; `paint` takes the same word. Pins and notes
   * of a drawing that has some already stay, with their numbers. */
  notes?: boolean
  /** The marks after every change; null when none are left. */
  onChange(drawing: Drawing | null): void
  /** Done, or Escape. Everything drawn went to `onChange` before. */
  onClose(): void
}

type Tool = MarkKind | 'select'
interface ToolChoice {
  value: Tool
  label: string
  title: string
  hint: string
}

const TOOLS: ToolChoice[] = [
  { value: 'draw', label: 'Draw', title: 'Draw a line by hand (D)', hint: 'Draw a line. Its number opens a note.' },
  { value: 'arrow', label: 'Arrow', title: 'Drag an arrow (A)', hint: 'Drag from tail to head, then add a note.' },
  { value: 'rect', label: 'Box', title: 'Drag a rectangle (R)', hint: 'Drag a rectangle, then add a note.' },
  { value: 'text', label: 'Text', title: 'Write on the picture (T)', hint: 'Click where the text goes.' },
  { value: 'pin', label: 'Pin', title: 'Put a numbered pin on a spot (P)', hint: 'Click a spot, then add a note.' },
]
const TOOL_KEYS = { d: 'draw', a: 'arrow', r: 'rect', t: 'text', p: 'pin' } as const

const PLAIN_TOOLS: ToolChoice[] = [
  { value: 'draw', label: 'Draw', title: 'Draw a line by hand (D)', hint: 'Draw a line.' },
  { value: 'arrow', label: 'Arrow', title: 'Drag an arrow (A)', hint: 'Drag from tail to head.' },
  { value: 'rect', label: 'Box', title: 'Drag a rectangle (R)', hint: 'Drag a rectangle.' },
  { value: 'text', label: 'Text', title: 'Write on the picture (T)', hint: 'Click where the text goes.' },
  {
    value: 'select',
    label: 'Select',
    title: 'Move, recolour or remove a mark (V)',
    hint: 'Drag or click a mark.',
  },
]
const PLAIN_TOOL_KEYS = { d: 'draw', a: 'arrow', r: 'rect', t: 'text', v: 'select' } as const

const COLORS = TONE_NAMES.map((name) => ({ name, value: toneColor(name) }))
const MIDDLE: Point = { x: 0.5, y: 0.5 }

export function DrawOnPicture({ picture, drawing = null, ...rest }: DrawOnPictureProps) {
  const opened = usePicture(picture)
  if (opened === null) return <div className="iii-draw" aria-busy="true" />
  if (opened === 'broken')
    return <Refused {...rest}>This picture can’t be opened, so there is nothing to draw on.</Refused>
  return <Opened key={opened.url} {...rest} picture={opened} drawing={drawing} />
}

interface OpenProps extends Omit<DrawOnPictureProps, 'picture' | 'drawing'> {
  picture: OpenPicture
  drawing: Drawing | null
}

/** Reads the marks once: what comes back from `onChange` later is what was
 * given out here, and must not close the picture under somebody's hands. */
function Opened({ drawing, ...rest }: OpenProps) {
  const [known] = useState(() => (drawing ? (readDrawing(drawing) ?? ('broken' as const)) : null))
  if (known === 'broken') return <Refused {...rest}>The marks on this picture can’t be read.</Refused>
  const { width, height } = rest.picture
  if (known && (known.width !== width || known.height !== height)) {
    return <Refused {...rest}>These marks belong to a picture of another size.</Refused>
  }
  return <Editor {...rest} drawing={known} />
}

/** Nothing is drawn and `onChange` stays silent, so what was kept is safe. */
function Refused({
  controls,
  onClose,
  children,
}: Pick<DrawOnPictureProps, 'controls' | 'onClose'> & { children: string }) {
  const { Button } = controls
  return (
    <div className="iii-draw iii-draw-refused">
      <p role="alert">{children}</p>
      <Button variant="secondary" size="sm" onClick={onClose}>
        Close
      </Button>
    </div>
  )
}

function Editor({ controls, picture, drawing, notes = true, onChange, onClose }: OpenProps) {
  const { Button, Toolbar } = controls
  const [session, setSession] = useState(() => startSession(picture, drawing))
  // Two events can come before the next render; the second goes on from here.
  const latestRef = useRef(session)
  const tools = notes ? TOOLS : PLAIN_TOOLS
  const [tool, setTool] = useState<Tool>('draw')
  const [color, setColor] = useState(COLORS[0]!.value)
  const rootRef = useRef<HTMLDivElement>(null)
  const stageRef = useRef<HTMLDivElement>(null)

  const act = (change: (session: Session) => Session) => {
    const before = latestRef.current
    const next = change(before)
    if (next === before) return
    latestRef.current = next
    setSession(next)
    if (next.history !== before.history) onChange(drawingOf(next.history.marks, picture))
  }
  /** Take a step that may take away the mark the keys are on: they go on from
   * the view then, where a dialog would put them on itself. */
  const go = (change: typeof undo) => {
    act((s) => step(s, change))
    const at = stageRef.current?.contains(document.activeElement) ? document.activeElement : null
    const id = at?.getAttribute('data-annotation-pin')
    if (id && !latestRef.current.history.marks.some((mark) => mark.id === id)) stageRef.current?.focus()
  }
  const back = () => go(undo)
  const forth = () => go(redo)
  const close = () => {
    act(closeOpen)
    onClose()
  }
  /** Without notes an open mark is a selected one: the colours are its own then,
   * and another tool lets go of it. */
  const pickColor = (next: string) => {
    const { open } = latestRef.current
    if (notes || !open?.color) setColor(next)
    if (open) act((s) => editMark(s, open.id, (mark) => (mark.color ? { ...mark, color: next } : mark)))
  }
  const pickTool = (next: Tool) => {
    if (!notes && next !== tool) act(closeOpen)
    setTool(next)
  }
  const put = (at: Point) => {
    if (tool === 'text') act((s) => putText(s, at, color))
    else if (tool === 'pin') act((s) => putMark(s, newPin(at)))
  }
  const removeOpen = () => {
    const { open } = latestRef.current
    if (open) act((s) => step(s, (h) => removeMark(h, open.id)))
    stageRef.current?.focus()
  }

  useEffect(() => stageRef.current?.focus(), [])

  // From the window's first turn on, so a dialog around this doesn't close as
  // well. The keys are ours in here, and around here: where the focus goes when
  // what had it is gone (the page, a dialog's own frame).
  const onKeyRef = useRef<(event: globalThis.KeyboardEvent) => void>(() => {})
  useEffect(() => {
    onKeyRef.current = (event) => {
      const target = event.target as HTMLElement | null
      if (event.defaultPrevented || isWriting(target)) return
      const root = rootRef.current
      if (!target || !root || !(root.contains(target) || target.contains(root))) return
      const action = markKeyAction<Tool>(event, isMac(), notes ? TOOL_KEYS : PLAIN_TOOL_KEYS)
      if (!action) return
      event.preventDefault()
      event.stopPropagation()
      if (action === 'undo') back()
      else if (action === 'redo') forth()
      else if (action !== 'end') pickTool(action.tool)
      else if (!notes && latestRef.current.open) act(closeOpen)
      else close()
    }
  })
  useEffect(() => {
    const onKeyDown = (event: globalThis.KeyboardEvent) => onKeyRef.current(event)
    window.addEventListener('keydown', onKeyDown, true)
    return () => window.removeEventListener('keydown', onKeyDown, true)
  }, [])

  /** Without a pointer, a pin or a text starts in the middle; arrows move it. */
  const onStageKey = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'Enter' || event.target !== event.currentTarget) return
    event.preventDefault()
    put(MIDDLE)
  }

  const { history, open } = session
  const count = history.marks.length
  const selected = notes ? undefined : history.marks.find((mark) => mark.id === open?.id)
  // The open mark counts as it was, or its note would go away under the hands
  // of whoever empties it.
  const wearsNumber = (mark: Mark) => needsNumber(mark.id === open?.id ? open : mark)
  return (
    <div ref={rootRef} className="iii-draw">
      <Toolbar
        aria-label="drawing tools"
        className="iii-draw-bar"
        end={
          <>
            {!notes && open ? (
              <Button variant="secondary" size="sm" onClick={removeOpen} title="remove this mark (Delete)">
                Remove
              </Button>
            ) : null}
            <Button variant="primary" size="sm" onClick={close} title="done drawing (Esc)">
              Done
            </Button>
          </>
        }
      >
        <DrawTools<Tool>
          controls={controls}
          tools={tools}
          tool={tool}
          onTool={pickTool}
          colors={COLORS}
          color={selected?.color ?? color}
          onColor={pickColor}
          canUndo={history.done.length > 0}
          canRedo={history.undone.length > 0}
          onUndo={back}
          onRedo={forth}
        />
        <span className="iii-draw-hint">{tools.find(({ value }) => value === tool)?.hint}</span>
        <span className="iii-draw-status" role="status">
          {`${count} ${count === 1 ? 'mark' : 'marks'}`}
        </span>
      </Toolbar>
      <div
        ref={stageRef}
        role="application"
        // biome-ignore lint/a11y/noNoninteractiveTabindex: the keys of the drawing start here
        tabIndex={0}
        aria-label={`picture to draw on; with ${notes ? 'Pin or Text' : 'Text'}, Enter puts one in the middle; the arrow keys move a mark`}
        className="iii-draw-stage"
        onKeyDown={onStageKey}
      >
        <MarkLayer<'select'>
          controls={controls}
          marks={history.marks}
          view={picture}
          tool={tool}
          color={color}
          lineWidth={lineWidth(picture)}
          wearsNumber={notes ? undefined : wearsNumber}
          openId={open?.id ?? null}
          onPoint={put}
          onDraw={(mark) => act((s) => putShape(s, mark, notes))}
          onOpen={(id) => act((s) => openMark(s, id))}
          onMove={(id, dx, dy) => act((s) => shiftMark(s, id, dx, dy))}
          onRemove={(id) => act((s) => step(s, (h) => removeMark(h, id)))}
          onNote={(id, note) => act((s) => editMark(s, id, (mark) => ({ ...mark, note })))}
          onText={(id, text) => act((s) => editMark(s, id, (mark) => ({ ...mark, text })))}
        >
          <img src={picture.url} alt="" draggable={false} />
        </MarkLayer>
      </div>
    </div>
  )
}
