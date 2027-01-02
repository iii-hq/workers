/**
 * Canvas (catalogue 7): pictures at their places, that the person moves and enlarges. Where everything goes is the
 * arithmetic of `@iii-dev/native-ui/surface`, the reference the hosts of the iii app are held to; here are the
 * gestures of a browser and what is drawn. The camera goes to its new place at once and the elements walk there with
 * a CSS transition, so a move of the boards and one of the camera are one.
 */

import {
  around,
  barAt,
  barRoom,
  bringIn,
  type Camera,
  drag,
  drawnRect,
  enlarge,
  freeArea,
  goTo,
  hold,
  type Inset,
  LINES,
  nearest,
  outlineOf,
  pageZoom,
  pictureFor,
  pinch,
  placed,
  placedLabels,
  pressAt,
  type Rect,
  regionOf,
  resized,
  scroll,
  TITLED,
  tapAt,
  toPlay,
  under,
  type World,
  wheelDp,
  wheelZoom,
  wholeBox,
} from '@iii-dev/native-ui/surface'
import {
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { catalog, type Json } from '../host/catalog'
import { dataUrl, fileId, type HostFile, isFile, textOf } from '../host/files'
import { roleClass } from './content'
import { common, hueColor, Icon, InWidgetContext, ItemContext, subscribed, useFire, useHost } from './core'
import { Failure, type Size, useBox, useFile } from './files'
import { Children, type NodeComponent, type NodeProps } from './node'
import { LabelOnly, SealedPage, showsPages } from './page'
import { Hatch } from './parts'
import { PinDisc, type PinMark } from './pieces'

interface Board extends Rect {
  id: string
  title?: string
  playable?: boolean
  files?: (HostFile & { w: number })[]
  state?: string
  dim?: boolean
  radius?: number
  a11y?: string
}
interface Label {
  id: string
  x: number
  y: number
  text: string
  detail?: string
  role?: string
  hue?: string
  place?: string
  minZoom?: number
}
interface PlacedPin extends PinMark {
  id: string
  board: string
  x: number
  y: number
}
interface Playing {
  board: string
  src: Json
  page?: { w: number; h?: number }
}

const { maxCanvasBoards, maxCanvasLabels, maxCanvasPins } = catalog.limits
/** From the last move until the surface is at rest. */
const REST_MS = 150
const VIEW_MS = 300
const WALK_MS = 400
const LONG_PRESS_MS = 500
const DOUBLE_TAP_MS = 350
/** How far a finger goes before it is a drag. */
const SLOP = 5

const listOf = <T,>(value: Json, most: number): T[] =>
  (Array.isArray(value) ? value.slice(0, most) : []).filter((v) => v && typeof v === 'object') as T[]
const objectOf = <T,>(value: Json): T | null =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as T) : null
const box = (r: Rect): CSSProperties => ({ left: r.x, top: r.y, width: r.w, height: r.h })
const meet = (a: Rect, b: Rect) => a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
const within = (a: Rect, b: Rect) => a.x >= b.x && a.y >= b.y && a.x + a.w <= b.x + b.w && a.y + a.h <= b.y + b.h
/** The bar, the map and the page: what is done on them is theirs. */
const own = (target: EventTarget | null) => (target as Element).closest?.('[data-own]') !== null
const titled = (b: Board) => Boolean(b.title) || b.playable === true
const kept = (v: number) => Math.min(1, Math.max(0, v))

function Canvas(props: NodeProps): ReactNode {
  const inWidget = useContext(InWidgetContext)
  const item = useContext(ItemContext)
  return inWidget || item ? <LabelOnly {...props} /> : <Surface {...props} />
}

function Surface({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const fire = useFire()
  const { node } = p
  const [el, setEl] = useState<HTMLDivElement | null>(null)
  const size = useBox(el)
  const [bar, setBar] = useState<HTMLDivElement | null>(null)
  const barSize = useBox(bar)
  const mode = p.en('mode') ?? 'browse'

  // ── What the script gives ─────────────────────────────────────────────────

  const rawBoards = p.raw('boards')
  const rawLabels = p.raw('labels')
  const world = useMemo(
    () => ({
      boards: placed(listOf<Board>(rawBoards, maxCanvasBoards)),
      labels: placedLabels(listOf<Label>(rawLabels, maxCanvasLabels)),
    }),
    [rawBoards, rawLabels],
  )
  const { boards, labels } = world
  const pins = listOf<PlacedPin>(p.raw('pins'), maxCanvasPins)
  const cursor = objectOf<{ board: string; x?: number; y?: number; label: string }>(p.raw('cursor'))
  const rawSelected = p.raw('selected')
  const ids = (Array.isArray(rawSelected) ? rawSelected : [rawSelected]) as string[]
  const chosen = boards.filter((b) => ids.includes(b.id))
  const selected = chosen.map((b) => b.id)
  const group = around(chosen)
  const more = Array.isArray(rawBoards) ? Math.max(0, rawBoards.length - maxCanvasBoards) : 0
  const free = freeArea(size, objectOf<Inset>(p.raw('inset')) ?? {})
  const bars = (node.slots.get(0)?.length ?? 0) > 0
  const barHeight = bars && chosen.length ? barSize[1] : 0

  const asked = objectOf<Playing>(p.raw('playing'))
  const wantsPage = asked && showsPages(host, 'Canvas') ? asked : null
  const board = isFile(wantsPage?.src ?? null) ? boards.find((b) => b.id === wantsPage?.board) : undefined
  const playing = board && board.state !== 'planned' ? board : null
  const live = useFile(playing ? (wantsPage?.src ?? null) : null, 'page', textOf)

  // ── The camera ────────────────────────────────────────────────────────────

  const [camera, setCamera] = useState<Camera | null>(null)
  const [walk, setWalk] = useState(0)
  /** How many times it came to rest: the pictures are chosen then. */
  const [rests, setRests] = useState(0)
  const [moving, setMoving] = useState(false)
  const last = useRef<{
    camera: Camera
    size: Size
    free: Rect
    world: World
    asked: number | undefined
    bar: number
    playing: string | null
  } | null>(null)
  /**
   * The view that holds, or waits for its boards; most: the largest zoom, of one that a page's start asked for; kept:
   * the bar it has made room for.
   */
  const holds = useRef<{ view: unknown; most?: number; kept?: number } | null>(null)
  const told = useRef('')
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const now = useRef({ world, free, mode })
  now.current = { world, free, mode }

  const rest = useCallback(() => {
    setMoving(false)
    setWalk(0)
    setRests((n) => n + 1)
    if (!last.current) return
    const region = regionOf(last.current.camera, now.current.free)
    const says = region.join(' ')
    if (says !== told.current) fire(node, 'region', region)
    told.current = says
  }, [fire, node])

  /** The camera's next place: at once, or walking there in `ms`; at rest a moment later. */
  const place = useCallback(
    (next: Camera, ms = 0) => {
      if (last.current) last.current.camera = next
      setCamera(next)
      setWalk(ms)
      setMoving(true)
      clearTimeout(timer.current)
      timer.current = setTimeout(rest, ms + REST_MS)
    },
    [rest],
  )
  useEffect(() => () => clearTimeout(timer.current), [])

  const freeId = `${free.x} ${free.y} ${free.w} ${free.h}`
  // biome-ignore lint/correctness/useExhaustiveDependencies: what the camera is worked out from, by value
  useLayoutEffect(() => {
    if (!size[0] || !size[1]) return
    const was = last.current
    const view = p.raw('view')
    const given = { world, free, selected, bar: barHeight }
    const all = goTo({ all: true }, given) ?? { x: 0, y: 0, zoom: 1 }
    const from = was?.camera ?? all
    const starts = playing && playing.id !== was?.playing ? playing : null
    const asks = (!was || node.asked !== was.asked) && objectOf(view) !== null
    let next: Camera = from
    let ms = 0
    if (asks) {
      const to = goTo(view, { ...given, from })
      const step = (view as { by?: unknown }).by !== undefined
      if (to || !step) holds.current = step || view === null ? null : { view }
      next = to ?? from
      ms = VIEW_MS
    } else if (starts && toPlay(from, starts, wantsPage?.page, given) !== from) {
      holds.current = { view: { boards: [starts.id] }, most: pageZoom(starts, wantsPage?.page) }
      next = toPlay(from, starts, wantsPage?.page, given)
      ms = VIEW_MS
    } else if (!was) {
      holds.current = { view: { all: true } }
    } else {
      const grew = was.size[0] !== size[0] || was.size[1] !== size[1]
      const { view: held, most, kept } = holds.current ?? {}
      if (held) next = goTo(held, { ...given, most, kept }) ?? hold(from, world, free)
      else next = grew ? resized(from, was.free, free, world) : hold(from, world, free)
      ms = grew ? 0 : VIEW_MS
    }
    if (holds.current) holds.current.kept = barRoom(holds.current.view, { ...given, kept: holds.current.kept })
    const walks = was !== null && was.world !== world
    last.current = {
      ...{ camera: next, size, free, world, bar: barHeight },
      ...{ asked: node.asked, playing: playing?.id ?? null },
    }
    if (!was) {
      // A new node is at rest at once.
      setCamera(next)
      rest()
    } else if (walks || asks || next.x !== from.x || next.y !== from.y || next.zoom !== from.zoom) {
      place(next, walks ? WALK_MS : ms)
    }
  }, [size, freeId, world, node.asked, barHeight, selected.join('\n'), playing?.id])

  /** A move of the person's own: the view that held ends, but for one that stands for a view (all, a board). */
  const go = (next: Camera, ms = 0, view: unknown = null) => {
    holds.current = view === null ? null : { view, kept: barRoom(view, { world, selected, bar: barHeight }) }
    place(next, ms)
  }
  const visit = (view: unknown) => {
    const to = goTo(view, { world, free, selected, bar: barHeight })
    if (to) go(to, VIEW_MS, view)
  }

  // ── Touch, mouse, wheel and keys ──────────────────────────────────────────

  const pointers = useRef(new Map<number, Size>())
  const gesture = useRef<{ at: Size; target: Element; moved: boolean; held: boolean } | null>(null)
  const press = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const tapped = useRef<{ time: number; at: Size; board: string | null } | null>(null)
  const still = mode === 'still'

  /** A place of the event in the box, whatever scale the box is drawn at. */
  const placeOf = (e: { clientX: number; clientY: number }): Size => {
    const r = el?.getBoundingClientRect()
    if (!r) return [0, 0]
    const scale = r.width && size[0] ? size[0] / r.width : 1
    return [(e.clientX - r.left) * scale, (e.clientY - r.top) * scale]
  }
  const tap = (at: Size, target: Element) => {
    if (!camera) return
    const before = tapped.current
    tapped.current = null
    const hears = ['open', 'play', 'select'].filter((event) => subscribed(p, event))
    const says = tapAt(camera, { boards, pins: pins.map((pin) => ({ ...pin, x: pin.x ?? 0, y: pin.y ?? 0 })) }, at, {
      hears,
      playing: playing?.id,
    })
    if (says[0] !== 'press') return fire(node, says[0], [says[1]])
    const label = hears.includes('select') && target.closest('[data-label]')?.getAttribute('data-label')
    if (label) return fire(node, 'select', [label])
    const [, id, x, y] = says
    const again =
      before && Date.now() - before.time < DOUBLE_TAP_MS && Math.hypot(at[0] - before.at[0], at[1] - before.at[1]) < 24
    if (mode === 'browse' && again) return visit(before.board === null ? { all: true } : { boards: [before.board] })
    tapped.current = { time: Date.now(), at, board: id }
    fire(node, 'press', [id, x, y])
  }
  const longPress = (at: Size) => {
    if (camera && subscribed(p, 'longPress')) fire(node, 'longPress', [...pressAt(camera, boards, at)])
  }

  const down = (e: PointerEvent) => {
    if (own(e.target) || (e.button !== 0 && e.button !== 1)) return
    const at = placeOf(e)
    pointers.current.set(e.pointerId, at)
    gesture.current = {
      at,
      target: e.target as Element,
      moved: pointers.current.size > 1 || e.button === 1,
      held: false,
    }
    clearTimeout(press.current)
    if (pointers.current.size === 1 && e.button === 0 && subscribed(p, 'longPress')) {
      press.current = setTimeout(() => {
        if (gesture.current) gesture.current.held = true
        longPress(at)
      }, LONG_PRESS_MS)
    }
  }
  const move = (e: PointerEvent) => {
    const from = pointers.current.get(e.pointerId)
    const g = gesture.current
    const cam = last.current?.camera
    if (!from || !g || !cam || g.held) return
    const at = placeOf(e)
    if (!g.moved && Math.hypot(at[0] - g.at[0], at[1] - g.at[1]) < SLOP) return
    if (!g.moved) e.currentTarget.setPointerCapture?.(e.pointerId)
    g.moved = true
    clearTimeout(press.current)
    if (still) return
    const other = [...pointers.current].find(([id]) => id !== e.pointerId)?.[1]
    pointers.current.set(e.pointerId, at)
    if (other) go(pinch(cam, [from, other], [at, other], world, free))
    else go(drag(cam, [at[0] - from[0], at[1] - from[1]], world, free))
  }
  const up = (e: PointerEvent) => {
    if (!pointers.current.delete(e.pointerId)) return
    clearTimeout(press.current)
    const g = gesture.current
    if (pointers.current.size) return
    gesture.current = null
    if (g && !g.moved && !g.held && e.type === 'pointerup') tap(g.at, g.target)
  }

  useEffect(() => {
    if (!el) return
    const wheel = (e: WheelEvent) => {
      const cam = last.current?.camera
      if (!cam || now.current.mode === 'still' || own(e.target)) return
      e.preventDefault()
      const { world, free } = now.current
      const turned = (d: number) => wheelDp(d, e.deltaMode === e.DOM_DELTA_LINE ? 'lines' : null)
      holds.current = null
      if (e.ctrlKey || e.metaKey) {
        const r = el.getBoundingClientRect()
        const scale = r.width ? el.offsetWidth / r.width : 1
        const at: Size = [(e.clientX - r.left) * scale, (e.clientY - r.top) * scale]
        place(enlarge(cam, wheelZoom(turned(e.deltaY)), at, world, free))
        return
      }
      const [dx, dy] = [turned(e.deltaX), turned(e.deltaY)]
      place(scroll(cam, e.shiftKey && !dx ? [dy, 0] : [dx, dy], world, free))
    }
    el.addEventListener('wheel', wheel, { passive: false })
    return () => el.removeEventListener('wheel', wheel)
  }, [el, place])

  /** The board an arrow asked for: once the script selects it, it comes into view. */
  const arrowed = useRef<string | null>(null)
  const first = chosen[0]
  // biome-ignore lint/correctness/useExhaustiveDependencies: only when another board is selected
  useEffect(() => {
    if (!first || arrowed.current !== first.id || !last.current || still) return
    arrowed.current = null
    const cam = last.current.camera
    const next = bringIn(cam, first, world, free)
    if (next !== cam) go(next, VIEW_MS)
  }, [first?.id])

  const keys = (e: KeyboardEvent) => {
    if (e.target !== e.currentTarget || !camera) return
    const middle: Size = [free.x + free.w / 2, free.y + free.h / 2]
    const done = () => e.preventDefault()
    const way = { ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down' }[e.key]
    if (way && subscribed(p, 'select')) {
      const id = nearest(boards, selected, way as 'left', under(camera, ...middle))
      if (id === null) return
      arrowed.current = id
      fire(node, 'select', [id])
      return done()
    }
    if (e.key === 'Enter' && first && subscribed(p, 'press')) {
      fire(node, 'press', [first.id, 0.5, 0.5])
      return done()
    }
    if (e.key === 'Escape' && (playing || mode === 'point') && subscribed(p, 'dismiss')) {
      fire(node, 'dismiss')
      return done()
    }
    if (still) return
    if (e.key === '+' || e.key === '=') go(enlarge(camera, 1.35, middle, world, free), VIEW_MS)
    else if (e.key === '-') go(enlarge(camera, 1 / 1.35, middle, world, free), VIEW_MS)
    else if (e.key === '0') visit({ all: true })
    else return
    done()
  }

  // ── The page that plays ───────────────────────────────────────────────────

  const { error, value: html } = live
  useEffect(() => {
    if (error) fire(node, 'error', [`${error.code}: ${error.message}`])
  }, [error, fire, node])
  const [ready, setReady] = useState<string | null>(null)
  const pageKey = playing && wantsPage ? `${playing.id} ${fileId(wantsPage.src as unknown as HostFile)}` : null
  useEffect(() => {
    if (!pageKey) setReady(null)
  }, [pageKey])

  // ── What is drawn ─────────────────────────────────────────────────────────

  const label = p.text('label')
  const attrs = common(p, parent, 'nui-canvas', p.num('height') === null && !p.num('weight') ? { height: 400 } : {})
  if (walk) attrs.style = { ...attrs.style, '--nui-walk': `${walk}ms` } as CSSProperties
  const cam = camera ?? { x: 0, y: 0, zoom: 1 }
  const shown: Rect = { x: -size[0] / 2, y: -size[1] / 2, w: size[0] * 2, h: size[1] * 2 }
  const near: Rect = { x: free.x - free.w / 2, y: free.y - free.h / 2, w: free.w * 2, h: free.h * 2 }
  const at = new Map(boards.map((b) => [b.id, drawnRect(cam, b)]))
  const drawnBoards = camera ? boards.filter((b) => meet(at.get(b.id) as Rect, shown)) : []

  const pinsDrawn = pins.flatMap((pin) => {
    const b = boards.find((x) => x.id === pin.board)
    const r = b && at.get(b.id)
    if (!b || !r || r.w < 28 || b.id === playing?.id) return []
    return [{ pin, dim: b.dim === true, at: [r.x + kept(pin.x) * r.w, r.y + kept(pin.y) * r.h] as Size }]
  })

  const pageAt = playing ? (at.get(playing.id) as Rect) : null
  const whole = wholeBox(world)
  const hasMap =
    p.bool('map') && !still && whole && size[0] >= 200 && size[1] >= 160 && !within(drawnRect(cam, whole), free)
  const wide = host.getState().env.windowClass === 'wide'
  const map = hasMap && whole && camera ? mapOf(whole, size, free, wide) : null
  const overPage = map && pageAt && meet(map.plate, pageAt)

  const barBoard: Board | null = first ? (chosen.length === 1 ? first : { ...(group as Rect), id: '' }) : null
  const barPlace =
    bars && barBoard && camera
      ? barAt(cam, chosen.some(titled) ? { ...barBoard, playable: true } : barBoard, barSize, free, {
          playing: playing !== null && chosen.includes(playing),
        })
      : null

  const outline = camera ? outlineOf(cam, chosen) : null
  const cursorBoard = cursor && cursor.board !== playing?.id ? at.get(cursor.board) : undefined

  return (
    // biome-ignore lint/a11y/useSemanticElements: no element is a surface
    <div
      ref={setEl}
      {...attrs}
      role="group"
      aria-label={label}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: the arrows, Enter and Escape are the surface's (surface.keys)
      tabIndex={0}
      data-mode={mode}
      data-walk={walk || undefined}
      data-moving={moving || undefined}
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={up}
      onPointerCancel={up}
      onContextMenu={(e) => {
        if (!subscribed(p, 'longPress') || own(e.target)) return
        e.preventDefault()
        clearTimeout(press.current)
        gesture.current = null
        pointers.current.clear()
        longPress(placeOf(e))
      }}
      onKeyDown={keys}
    >
      {drawnBoards.map((b) => (
        <BoardView
          key={b.id}
          board={b}
          at={at.get(b.id) as Rect}
          zoom={cam.zoom}
          rests={rests}
          near={meet(at.get(b.id) as Rect, near)}
          name={[b.a11y ?? b.title ?? `${boards.indexOf(b) + 1}`, STATE_WORDS[b.state ?? '']]
            .filter(Boolean)
            .join(', ')}
          selected={selected.includes(b.id)}
          onPress={() => fire(node, 'press', [b.id, 0.5, 0.5])}
        />
      ))}
      {playing && pageAt && camera && html !== null && !error ? (
        <LivePage
          key={pageKey}
          html={html}
          title={playing.a11y ?? playing.title ?? label}
          board={playing}
          at={pageAt}
          page={wantsPage?.page}
          hidden={moving}
          waits={ready !== pageKey}
          onReady={() => {
            if (ready !== pageKey) fire(node, 'ready')
            setReady(pageKey)
          }}
          onLink={(href) => fire(node, 'link', [href])}
          onEscape={() => fire(node, 'dismiss')}
        />
      ) : null}
      {error && pageAt ? (
        <div className="nui-canvas-failed" style={box(pageAt)} data-own>
          <Failure code={error.code} retry={live.retry} />
        </div>
      ) : null}
      {outline ? (
        <span
          className="nui-canvas-outline"
          style={{
            ...box(outline),
            borderRadius: chosen.length > 1 ? 8 : cornerOf(first, drawnRect(cam, first)) + 3,
          }}
        />
      ) : null}
      {drawnBoards.map((b) => {
        const r = at.get(b.id) as Rect
        return titled(b) && r.w >= TITLED ? (
          <span
            key={b.id}
            className="nui-canvas-title nui-t-smallStrong"
            style={{ left: r.x, top: r.y - 6 - LINES.smallStrong, maxWidth: r.w }}
            data-selected={selected.includes(b.id) || undefined}
            data-dim={b.dim || undefined}
          >
            {b.playable ? <i className="nui-canvas-play" /> : null}
            <span className="nui-one-line">{b.title}</span>
          </span>
        ) : null
      })}
      {camera ? labelsOf(labels, boards, cam) : null}
      {pinsDrawn.map(({ pin, dim, at: [x, y] }) => (
        <span key={pin.id} className="nui-canvas-pin" style={{ left: x, top: y }} data-dim={dim || undefined}>
          <PinDisc {...pin} on="picture" />
        </span>
      ))}
      {cursor && cursorBoard ? (
        <span
          className="nui-canvas-cursor"
          style={{
            left: cursorBoard.x + kept(cursor.x ?? 0.5) * cursorBoard.w,
            top: cursorBoard.y + kept(cursor.y ?? 0.5) * cursorBoard.h,
          }}
        >
          <svg width="16" height="22" viewBox="0 0 16 22" aria-hidden="true">
            <path d="M1 1v17l4.4-4 3 6.4 3-1.4-3-6.2h6.2z" />
          </svg>
          {cursor.label ? <span className="nui-t-smallStrong">{String(cursor.label).slice(0, 40)}</span> : null}
        </span>
      ) : null}
      {map && whole && !overPage ? (
        <SurfaceMap
          {...map}
          whole={whole}
          boards={boards}
          done={new Set(pins.filter((n) => n.state === 'done').map((n) => n.board))}
          seen={regionOf(cam, free)}
          onMiddle={([x, y]) => {
            const middle = { x: x - free.w / 2 / cam.zoom, y: y - free.h / 2 / cam.zoom }
            go(hold({ x: middle.x - free.x / cam.zoom, y: middle.y - free.y / cam.zoom, zoom: cam.zoom }, world, free))
          }}
        />
      ) : null}
      {bars && chosen.length ? (
        <div
          ref={setBar}
          className="nui-canvas-bar"
          data-own
          data-hidden={!barPlace || moving || undefined}
          style={{ left: barPlace?.x ?? 0, top: barPlace?.y ?? 0, maxWidth: Math.max(0, free.w - 24) }}
        >
          <Children node={node} slot={0} parent="row" />
        </div>
      ) : null}
      {more ? (
        <span className="nui-canvas-more nui-t-small" style={{ bottom: size[1] - free.y - free.h + 12 }}>
          {more} more
        </span>
      ) : null}
    </div>
  )
}

const STATE_WORDS: Record<string, string> = { planned: 'empty', drawing: 'being drawn' }

const cornerOf = (b: Board, r: Rect): number => Math.min((b.radius ?? 24) * (r.w / b.w), 10, Math.min(r.w, r.h) / 2)

// ── A board ──────────────────────────────────────────────────────────────────

interface BoardViewProps {
  board: Board
  at: Rect
  zoom: number
  rests: number
  near: boolean
  name: string
  selected: boolean
  onPress: () => void
}

function BoardView({ board, at, zoom, rests, near, name, selected, onPress }: BoardViewProps): ReactNode {
  const planned = board.state === 'planned'
  const { url, failed } = useBoardPicture(board, zoom, rests, near && !planned)
  const drawing = board.state === 'drawing'
  // From drawing to ready the new picture uncovers over what was there; any other takes its place at once.
  const was = useRef({ drawing, url })
  const [uncovers, setUncovers] = useState<{ url: string; over: string | null } | null>(null)
  useEffect(() => {
    if (was.current.drawing && !drawing && url && url !== was.current.url) {
      setUncovers({ url, over: was.current.url })
      was.current = { drawing, url }
    } else if (drawing) was.current = { drawing, url }
  }, [drawing, url])
  const over = uncovers && uncovers.url === url ? uncovers : null
  return (
    <button
      type="button"
      tabIndex={-1}
      className="nui-canvas-board"
      style={{ ...box(at), borderRadius: cornerOf(board, at) }}
      aria-label={name}
      aria-pressed={selected}
      data-state={planned ? 'planned' : drawing ? 'drawing' : 'ready'}
      data-dim={board.dim || undefined}
      data-board={board.id}
      // A pointer's own click was told as a tap: this is a screen reader's.
      onClick={(e) => e.detail === 0 && onPress()}
    >
      {over?.over ? <img src={over.over} alt="" draggable={false} /> : null}
      {url && !planned ? (
        <img src={url} alt="" draggable={false} data-uncovers={over ? true : undefined} />
      ) : failed && !planned ? (
        <Icon name="image" size={16} color="var(--nui-faint)" />
      ) : null}
      {drawing ? <Hatch board /> : null}
    </button>
  )
}

/** The picture of a board: the width it takes is chosen each time the surface comes to rest (surface.pictures). */
function useBoardPicture(
  board: Board,
  zoom: number,
  rests: number,
  wanted: boolean,
): { url: string | null; failed: boolean } {
  const host = useHost()
  const files = (Array.isArray(board.files) ? board.files : []).filter((f) => isFile(f) && f.w > 0)
  const id = JSON.stringify(files)
  const [has, setHas] = useState<{ id: string; urls: Map<number, string>; failed: boolean }>({
    id,
    urls: new Map(),
    failed: false,
  })
  /** What was drawn of another picture: it stays until one of this comes. */
  const old = useRef<string | null>(null)
  const urls = has.id === id ? has.urls : new Map<number, string>()
  const density = globalThis.devicePixelRatio || 1
  const widths = files.map((f) => f.w)
  const { asks, draws } = pictureFor(widths, board, zoom, density, [...urls.keys()])
  // biome-ignore lint/correctness/useExhaustiveDependencies: chosen at rest, and for other files; never while it moves
  useEffect(() => {
    const file = wanted && asks !== null ? files.find((f) => f.w === asks) : undefined
    if (!file) return
    let gone = false
    host
      .readFile(file, 'picture')
      .then(dataUrl)
      .then(
        (url) =>
          gone || setHas((h) => ({ id, urls: new Map(h.id === id ? h.urls : []).set(file.w, url), failed: false })),
        () => gone || setHas((h) => ({ id, urls: h.id === id ? h.urls : new Map(), failed: true })),
      )
    return () => {
      gone = true
    }
  }, [host, id, rests, wanted])
  const drawn = draws === null ? null : (urls.get(draws) ?? null)
  const failed = has.id === id && has.failed && !drawn
  useEffect(() => {
    if (drawn || failed || !files.length) old.current = drawn
  }, [drawn, failed, files.length])
  return { url: drawn ?? (failed || !files.length ? null : old.current), failed }
}

// ── The live page of a board ─────────────────────────────────────────────────

interface LivePageProps {
  html: string
  title: string
  board: Board
  at: Rect
  page?: { w: number; h?: number }
  hidden: boolean
  /** Until its first frame the board's picture shows. */
  waits: boolean
  onReady: () => void
  onLink: (href: string) => void
  onEscape: () => void
}

function LivePage({ html, title, board, at, page, hidden, waits, ...on }: LivePageProps): ReactNode {
  const { minPageWidth, maxPageWidth, minPageHeight, maxPageHeight } = catalog.limits
  const w = Math.min(maxPageWidth, Math.max(minPageWidth, page?.w ?? board.w))
  const h = Math.min(maxPageHeight, Math.max(minPageHeight, page?.h ?? (board.h * w) / board.w))
  return (
    <div className="nui-canvas-page" style={{ ...box(at), borderRadius: cornerOf(board, at) }} data-own>
      <SealedPage html={html} title={title} w={w} h={h} scale={at.w / w} hidden={hidden || waits} {...on} />
    </div>
  )
}

// ── Labels and the map ───────────────────────────────────────────────────────

/** The labels at their places, each cut before the nearest one to its right that has some of its height. */
function labelsOf(labels: Label[], boards: Board[], cam: Camera): ReactNode {
  const at = labels
    .filter((l) => cam.zoom >= (l.minZoom ?? 0))
    .map((l) => {
      const below = l.place === 'below'
      const role = l.role ?? (below ? 'strong' : 'heading')
      const line = LINES[role] ?? LINES.body
      const x = (l.x - cam.x) * cam.zoom
      const y = (l.y - cam.y) * cam.zoom
      const onTitles = boards.some((b) => titled(b) && Math.abs(b.y - l.y) <= 0.5)
      const top = below ? y + 10 : y - (onTitles ? 6 + LINES.smallStrong : 0) - 6 - line
      return { l, below, role, x, top, h: line + (below && l.detail ? LINES.small : 0) }
    })
  return at.map((a) => {
    const right = at.filter((b) => b.x > a.x && b.top < a.top + a.h && a.top < b.top + b.h).map((b) => b.x)
    const hue = hueColor(a.l.hue)
    return (
      <span
        key={a.l.id}
        className="nui-canvas-label"
        data-label={a.l.id}
        data-place={a.below ? 'below' : 'above'}
        style={{
          left: a.x,
          top: a.top,
          maxWidth: right.length ? Math.max(0, Math.min(...right) - 12 - a.x) : undefined,
        }}
      >
        <span className={`nui-one-line ${roleClass(a.role)}`}>
          {hue ? <i style={{ background: hue }} /> : null}
          {a.l.text}
        </span>
        {a.l.detail ? <span className="nui-one-line nui-t-small">{a.l.detail}</span> : null}
      </span>
    )
  })
}

/** Where the small copy of the surface stands, and how large a unit is in it. */
function mapOf(whole: Rect, size: Size, free: Rect, wide: boolean): { plate: Rect; unit: number } {
  const unit = (size[0] < 600 ? 96 : 132) / Math.max(whole.w, whole.h)
  const [w, h] = [whole.w * unit + 16, whole.h * unit + 16]
  const x = wide ? free.x + 12 : free.x + free.w - 12 - w
  return { plate: { x, y: free.y + free.h - 12 - h, w, h }, unit }
}

function SurfaceMap({
  plate,
  unit,
  whole,
  boards,
  done,
  seen: [sx, sy, sw, sh],
  onMiddle,
}: {
  plate: Rect
  unit: number
  whole: Rect
  boards: Board[]
  done: Set<string>
  seen: [number, number, number, number, number]
  onMiddle: (at: Size) => void
}): ReactNode {
  const [w, h] = [plate.w - 16, plate.h - 16]
  const middle = (e: PointerEvent) => {
    const r = e.currentTarget.getBoundingClientRect()
    const scale = r.width ? w / r.width : 1
    const at = (from: number, client: number) => ((client - from) * scale) / unit
    onMiddle([whole.x + at(r.left, e.clientX), whole.y + at(r.top, e.clientY)])
  }
  const cut = (v: number, most: number) => Math.min(most, Math.max(0, v))
  const [x1, y1] = [cut((sx - whole.x) * unit, w), cut((sy - whole.y) * unit, h)]
  const [x2, y2] = [cut((sx + sw - whole.x) * unit, w), cut((sy + sh - whole.y) * unit, h)]
  return (
    <div className="nui-canvas-map" style={box(plate)} data-own aria-hidden>
      <svg
        width={w}
        height={h}
        aria-hidden="true"
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture?.(e.pointerId)
          middle(e)
        }}
        onPointerMove={(e) => e.buttons === 1 && middle(e)}
      >
        {boards.map((b) => (
          <rect
            key={b.id}
            x={(b.x - whole.x) * unit}
            y={(b.y - whole.y) * unit}
            width={Math.max(1, b.w * unit)}
            height={Math.max(1, b.h * unit)}
            data-state={b.state === 'planned' ? 'planned' : done.has(b.id) ? 'done' : undefined}
          />
        ))}
        <rect
          className="nui-canvas-seen"
          x={x1 + 0.75}
          y={y1 + 0.75}
          width={Math.max(0, x2 - x1 - 1.5)}
          height={Math.max(0, y2 - y1 - 1.5)}
        />
      </svg>
    </div>
  )
}

export const SURFACE_COMPONENTS: Record<string, NodeComponent> = { Canvas }
