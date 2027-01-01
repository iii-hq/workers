/**
 * A picture with the marks on it, and the pointer that draws them.
 *
 * Every mark has a handle, its number or a text's own words, and only the
 * handles take the pointer: a new mark can start inside a box or cross a
 * line. A mark that wears no number is taken by its own lines, with the tool
 * `select` alone, so nothing but the marks is on the picture. Places are
 * fractions of the picture, read from where it is painted at that moment, so
 * they hold at any size.
 */

import {
  type CSSProperties,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from 'react'
import type { DrawControls } from './controls'
import { NoteField, TextField } from './MarkFields'
import { MarkHandle } from './MarkHandle'
import {
  clamp,
  isStray,
  type Mark,
  type MarkKind,
  markKind,
  newLine,
  newShape,
  numbered,
  placeIn,
  type ShapeKind,
  type ShapeMark,
  type Size,
} from './marks'
import { Shape } from './Shape'
import { addStrokePoint, farEnough, openStrokePath, type Point, type StrokeGeometry, startStroke } from './stroke'

/** A tool draws its own kind of mark; any other tool (`Other`: a page may pick
 * something of its own) says where it was clicked. */
export interface MarkLayerProps<Other extends string = never> {
  controls: Pick<DrawControls, 'IconButton' | 'Input'>
  marks: readonly Mark[]
  /** The size the picture is measured in. */
  view: Size
  tool: MarkKind | Other
  /** The colour of the next box, arrow or line. */
  color: string
  /** Its width in the view's pixels; without one it is the same on every screen. */
  lineWidth?: number
  /** Which marks wear a number; without this all of them do. */
  wearsNumber?(mark: Mark): boolean
  /** The mark whose note is open, the text that is being written, or the mark
   * without a number that is selected. */
  openId: string | null
  /** A click with a tool that draws no shape. */
  onPoint(at: Point): void
  /** A finished box, arrow or line. */
  onDraw(mark: ShapeMark): void
  onOpen(id: string | null): void
  onMove(id: string, dx: number, dy: number): void
  onRemove(id: string): void
  onNote(id: string, note: string): void
  /** The words of a text, for a page whose tools make some. */
  onText?(id: string, text: string): void
  /** A box, an arrow or a line is begun, or done with. */
  onDrawing?(drawing: boolean): void
  /** The picture. */
  children: ReactNode
}

const isOnMark = (target: EventTarget) =>
  (target as Element).closest('[data-annotation-pin], [data-annotation-callout], .iii-draw-grip') !== null

const isShape = (tool: string): tool is ShapeKind => tool === 'rect' || tool === 'arrow' || tool === 'draw'

type Drawing =
  | { pointer: number; kind: 'rect' | 'arrow'; mark: ShapeMark }
  | { pointer: number; kind: 'draw'; line: StrokeGeometry; closed: string[] }

/** The moves the browser folded into one event: a quick line needs them all. */
function movesOf(event: PointerEvent): readonly { clientX: number; clientY: number }[] {
  const moves = event.nativeEvent.getCoalescedEvents?.() ?? []
  return moves.length > 0 ? moves : [event]
}

export function MarkLayer<Other extends string = never>({
  controls,
  marks,
  view,
  tool,
  color,
  lineWidth,
  wearsNumber,
  openId,
  onPoint,
  onDraw,
  onOpen,
  onMove,
  onRemove,
  onNote,
  onText,
  onDrawing,
  children,
}: MarkLayerProps<Other>) {
  const layerRef = useRef<HTMLDivElement>(null)
  const pictureRef = useRef<HTMLDivElement>(null)
  const drawingRef = useRef<Drawing | null>(null)
  /** The click to come is a point of its own. */
  const tapRef = useRef(false)
  /** Since the last press a mark has been dragged. */
  const draggedRef = useRef(false)
  // What is being drawn, as it is painted; the mark exists once it is done.
  const [shape, setShape] = useState<Mark | null>(null)
  const [line, setLine] = useState<{ closed: readonly string[]; open: string } | null>(null)

  // Chrome lets a quick stroke fling on for up to a second, though nothing
  // scrolls here, and the next tap, on whatever button, only stops the fling.
  // React listens passively, which can't prevent that. Only for a stroke or a
  // drag: a tap that shakes a little has to stay a click, also on an iPhone,
  // which makes none once a move was prevented.
  useEffect(() => {
    const layer = layerRef.current
    const stay = (event: TouchEvent) => {
      if (drawingRef.current || draggedRef.current) event.preventDefault()
    }
    layer?.addEventListener('touchmove', stay, { passive: false })
    return () => layer?.removeEventListener('touchmove', stay)
  }, [])

  const placeOf = (at: { clientX: number; clientY: number }) => {
    const picture = pictureRef.current
    return picture ? placeIn(picture.getBoundingClientRect(), at.clientX, at.clientY) : null
  }
  const inView = (at: Point): Point => ({ x: clamp(at.x) * view.width, y: clamp(at.y) * view.height })

  const styled = (mark: ShapeMark): ShapeMark => (lineWidth ? { ...mark, lineWidth } : mark)

  const start = (event: PointerEvent<HTMLDivElement>) => {
    tapRef.current = false
    if (event.button !== 0 || !event.isPrimary || drawingRef.current) return
    if (isOnMark(event.target)) return
    const at = placeOf(event)
    if (!at || at.x < 0 || at.x > 1 || at.y < 0 || at.y > 1) return
    event.preventDefault()
    if (openId) onOpen(null)
    const pointer = event.pointerId
    if (!isShape(tool)) {
      // After a tap the browser moves the focus, and a phone opens its keyboard
      // for a click only: the field that opens has to wait for it.
      tapRef.current = tool === 'text' || event.pointerType === 'touch' || event.pointerType === 'pen'
      if (!tapRef.current) onPoint(at)
      return
    }
    if (tool === 'draw') {
      const stroke = startStroke(inView(at))
      drawingRef.current = { pointer, kind: 'draw', line: stroke, closed: [] }
      setLine({ closed: [], open: openStrokePath(stroke) })
    } else {
      const mark = styled(newShape(tool, at, at, color))
      drawingRef.current = { pointer, kind: tool, mark }
      setShape(mark)
    }
    onDrawing?.(true)
    try {
      event.currentTarget.setPointerCapture(pointer)
    } catch {
      // Released already; the line then ends at the picture's edge.
    }
  }

  const move = (event: PointerEvent<HTMLDivElement>) => {
    const drawing = drawingRef.current
    if (!drawing || drawing.pointer !== event.pointerId) return
    if (drawing.kind !== 'draw') {
      const at = placeOf(event)
      if (!at) return
      drawing.mark = { ...drawing.mark, x2: clamp(at.x), y2: clamp(at.y) }
      setShape(drawing.mark)
      return
    }
    for (const step of movesOf(event)) {
      const at = placeOf(step)
      if (!at) continue
      const point = inView(at)
      if (!farEnough(drawing.line.points[drawing.line.points.length - 1]!, point)) continue
      const closed = addStrokePoint(drawing.line, point)
      if (closed !== null) drawing.closed = [...drawing.closed, closed]
    }
    setLine({ closed: drawing.closed, open: openStrokePath(drawing.line) })
  }

  /** The system took the pointer away (a gesture, a palm): no mark. */
  const cancel = (event: PointerEvent<HTMLDivElement>) => {
    const drawing = drawingRef.current
    if (!drawing || drawing.pointer !== event.pointerId) return null
    drawingRef.current = null
    setShape(null)
    setLine(null)
    onDrawing?.(false)
    return drawing
  }

  const end = (event: PointerEvent<HTMLDivElement>) => {
    const drawing = cancel(event)
    if (!drawing) return
    const mark = drawing.kind === 'draw' ? styled(newLine(drawing.line.points, view, color)) : drawing.mark
    if (!isStray(mark)) onDraw(mark)
  }

  const tap = (event: MouseEvent<HTMLDivElement>) => {
    // A press that was let go outside made no click. The next one may be Enter
    // on a mark, and that is no point on the picture.
    const isPoint = tapRef.current && !isOnMark(event.target)
    tapRef.current = false
    const at = isPoint ? placeOf(event) : null
    if (at) onPoint({ x: clamp(at.x), y: clamp(at.y) })
  }

  const all = numbered(marks, wearsNumber)
  // Where marks go without a number, the tools that draw have the picture to
  // themselves, and the mark that is dragged or has the keys is the only one
  // that can be selected: colour, Remove and the keys all mean the same.
  const isPlain = wearsNumber !== undefined
  const drawsOver = isPlain && isShape(tool)
  const open = all.find(({ mark }) => mark.id === openId)
  // A removed mark takes its handle along; the keys go on from the view.
  const remove = (id: string) => {
    onRemove(id)
    focusView()
  }
  const focusView = () => pictureRef.current?.closest<HTMLElement>('[role="application"]')?.focus()
  const focusHandle = (id: string) =>
    pictureRef.current?.querySelector<HTMLElement>(`[data-annotation-pin="${CSS.escape(id)}"]`)?.focus()

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the view around it has the role and the keys
    // biome-ignore lint/a11y/useKeyWithClickEvents: a mark is put with Enter on that view
    <div
      ref={layerRef}
      className="iii-draw-layer"
      style={{ '--draw-ratio': view.width / view.height } as CSSProperties}
      onPointerDownCapture={() => {
        draggedRef.current = false
      }}
      onPointerDown={start}
      onPointerMove={move}
      onPointerUp={end}
      onPointerCancel={cancel}
      onClick={tap}
    >
      <div ref={pictureRef} className="iii-draw-picture">
        {children}
        <svg // lint-allow no-inline-svg: the person's own drawing
          aria-hidden="true"
          className="iii-draw-shapes"
          viewBox={`0 0 ${view.width} ${view.height}`}
          preserveAspectRatio="none"
        >
          {marks.map((mark) =>
            // While it is written, a text is its field.
            mark.id === openId && markKind(mark) === 'text' ? null : (
              <Shape key={mark.id} mark={mark} width={view.width} height={view.height} />
            ),
          )}
          {shape ? <Shape mark={shape} width={view.width} height={view.height} /> : null}
          {line ? (
            <g stroke={color} strokeWidth={lineWidth}>
              {line.closed.map((d) => (
                <path key={d.slice(0, 40)} d={d} />
              ))}
              <path d={line.open} />
            </g>
          ) : null}
        </svg>
        {all.map(({ mark, number }) => (
          <MarkHandle
            key={mark.id}
            mark={mark}
            view={view}
            number={number}
            open={mark.id === openId}
            takesPointer={number !== null || (markKind(mark) === 'text' ? !drawsOver : tool === 'select')}
            placeOf={placeOf}
            onOpen={() => onOpen(mark.id === openId ? null : mark.id)}
            onDrag={() => {
              draggedRef.current = true
              if (!isPlain || mark.id === openId) return
              onOpen(number === null && markKind(mark) !== 'text' ? mark.id : null)
            }}
            onFocus={() => {
              if (isPlain && openId && mark.id !== openId) onOpen(null)
            }}
            onMove={(dx, dy) => onMove(mark.id, dx, dy)}
            onRemove={() => remove(mark.id)}
          />
        ))}
        {open && open.number !== null ? (
          <NoteField
            key={open.mark.id}
            controls={controls}
            mark={open.mark}
            number={open.number}
            onNote={(note) => onNote(open.mark.id, note)}
            onRemove={() => remove(open.mark.id)}
            onDone={() => {
              onOpen(null)
              focusHandle(open.mark.id)
            }}
          />
        ) : null}
        {open && markKind(open.mark) === 'text' ? (
          <TextField
            key={open.mark.id}
            mark={open.mark}
            view={view}
            onText={(text) => onText?.(open.mark.id, text)}
            onDone={() => {
              onOpen(null)
              if (isStray(open.mark)) focusView()
              else focusHandle(open.mark.id)
            }}
          />
        ) : null}
      </div>
    </div>
  )
}
