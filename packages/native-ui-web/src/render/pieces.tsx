/** Catalogue 7's small pieces: Compare, Blocks and Pin, and what a Canvas draws with them (the pin's disc, the hatch). */

import { placeCompare, type Rect, readRegion } from '@iii-dev/native-ui/surface'
import {
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
  useContext,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { catalog, type Json } from '../host/catalog'
import { common, hueColor, InWidgetContext, ItemContext, subscribed, useHost } from './core'
import { Failure, type Shown, useBox, usePicture } from './files'
import type { NodeComponent, NodeProps } from './node'
import { Hatch, type PartBlock, PartBlocks } from './parts'

// ── The hatch, and a pin ─────────────────────────────────────────────────────

export interface PinMark {
  n?: number
  state?: string
  hue?: string
  active?: boolean
}

/**
 * A note's number (surface.pin). On a `picture` its colours are its own, with an edge and a shadow; as the component
 * it is in the ink, on what it stands on. A hue is the ring's, never the number's.
 */
export function PinDisc({
  n,
  state,
  hue,
  active,
  on,
  size: given = 24,
  ink,
}: PinMark & { on: 'picture' | 'page'; size?: number; ink?: string }): ReactNode {
  const over = on === 'picture'
  const done = state === 'done'
  const across = over ? (active ? 33 : done ? 20 : 28) : given
  const edge = over ? 1.5 : 0
  const size = across + 2 * edge
  const c = size / 2
  const r = across / 2 - 1
  const ring = ink ?? hueColor(hue) ?? (over ? '#ffffff' : 'var(--nui-text)')
  const disc = over ? '#0a0a0a' : 'var(--nui-ground)'
  const round = 2 * Math.PI * r
  const number = Number.isInteger(n) && (n as number) >= 1 && (n as number) <= 999 ? (n as number) : null
  const tick = across / (over ? 28 : 24)
  const font = (over ? 13 : across / 2) * (number !== null && number > 99 ? 0.78 : 1)
  return (
    <svg
      className="nui-pin"
      data-on={on}
      data-state={state ?? 'draft'}
      width={size}
      height={size}
      viewBox={`0 0 ${size} ${size}`}
      aria-hidden="true"
    >
      <circle cx={c} cy={c} r={c} fill={disc} />
      <circle
        cx={c}
        cy={c}
        r={r}
        fill={done ? ring : 'none'}
        stroke={ring}
        strokeWidth={2}
        strokeOpacity={state === 'doing' ? 0.35 : 1}
        strokeDasharray={state === 'waiting' ? `${round / 16}` : undefined}
      />
      {state === 'doing' ? (
        <circle
          className="nui-pin-turns"
          cx={c}
          cy={c}
          r={r}
          fill="none"
          stroke={ring}
          strokeWidth={2}
          strokeDasharray={`${round / 4} ${(3 * round) / 4}`}
        />
      ) : null}
      {done ? (
        <path
          d={`M${c - 4.5 * tick} ${c + 0.5 * tick}l${3 * tick} ${3 * tick} ${6 * tick}-${6.5 * tick}`}
          fill="none"
          stroke={disc}
          strokeWidth={2}
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      ) : number !== null ? (
        <text
          x={c}
          y={c}
          fill={over ? '#ffffff' : 'var(--nui-text)'}
          fontSize={font}
          textAnchor="middle"
          dominantBaseline="central"
        >
          {number}
        </text>
      ) : null}
    </svg>
  )
}

function Pin({ p, parent }: NodeProps): ReactNode {
  const n = p.num('n') ?? undefined
  const state = p.en('state') ?? 'draft'
  const attrs = common(p, parent, 'nui-natural nui-pin-node')
  const words = [n ? `Note ${n}` : 'Note', state === 'draft' ? 'not sent' : state].join(', ')
  return (
    <span {...attrs} role="img" aria-label={attrs['aria-label'] ?? words}>
      <PinDisc
        n={n}
        state={state}
        hue={p.en('hue') ?? undefined}
        on="page"
        size={Math.min(40, Math.max(16, p.num('size') ?? 24))}
      />
    </span>
  )
}

// ── Blocks ───────────────────────────────────────────────────────────────────

interface Block {
  state?: string
  w?: number
  hue?: string
}

/** Whether anything of catalogue 8 is asked of it: those blocks are drawn with the other things made of parts. */
const speaksParts = ({ p }: NodeProps): boolean => {
  const items = p.raw('items')
  return (
    p.raw('hue') !== null ||
    p.en('size') === 'square' ||
    p.raw('selected') !== null ||
    subscribed(p, 'select') ||
    (Array.isArray(items) && (items as PartBlock[]).some((b) => b?.ask || b?.live || b?.state === 'review'))
  )
}
const Blocks = (props: NodeProps): ReactNode =>
  speaksParts(props) ? <PartBlocks {...props} /> : <InkBlocks {...props} />

const LEAST_BLOCK = 6
/** Room for +N after the last block, with its gap. */
const plus = (n: number) => 12 + 7 * String(n).length

function InkBlocks({ p, parent }: NodeProps): ReactNode {
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [room] = useBox(el)
  const given = p.raw('items')
  const items = (Array.isArray(given) ? given : []) as Block[]
  const tile = p.en('size') === 'tile'
  const tall = p.num('height')
  const height = tall !== null && tall > 0 ? tall : tile ? 64 : 14
  const gap = tile ? 4 : 3
  // A tile has a width of its own, unless the node does: then the blocks share it, as a line's always do.
  const shares = !tile || p.num('width') !== null
  const one = (26 * height) / 64
  const wide = (b: Block) => Math.min(4, Math.max(1, Number.isInteger(b?.w) ? (b.w as number) : 1))
  const own = (b: Block) => wide(b) * one + (wide(b) - 1) * gap
  const fits = (list: Block[], within: number) => {
    const gaps = gap * (list.length - 1)
    if (!shares) return list.reduce((sum, b) => sum + own(b), gaps) <= within
    const all = list.reduce((sum, b) => sum + wide(b), 0)
    return (within - gaps) / all >= LEAST_BLOCK
  }
  let shown = items.slice(0, catalog.limits.maxBlocks)
  // Half a pixel for what a browser rounds.
  while (shown.length && room) {
    const left = items.length - shown.length
    if (fits(shown, room + 0.5 - (left ? plus(left) : 0))) break
    shown = shown.slice(0, -1)
  }
  const more = items.length - shown.length
  return (
    <div
      ref={setEl}
      {...common(p, parent, tile ? 'nui-blocks nui-blocks-tile' : 'nui-blocks', { height, gap })}
      role="img"
      aria-label={p.text('label')}
    >
      {shown.map((b, i) => {
        const hue = b.state === 'past' ? null : hueColor(b.hue)
        return (
          <span
            // biome-ignore lint/suspicious/noArrayIndexKey: blocks are positional
            key={i}
            className="nui-block"
            data-state={['doing', 'todo', 'past'].includes(b.state ?? '') ? b.state : 'done'}
            style={{
              ...(hue ? { color: hue } : null),
              ...(shares ? { flex: `${wide(b)} 1 0px`, minWidth: LEAST_BLOCK } : { flex: `0 0 ${own(b)}px` }),
            }}
          >
            {b.state === 'doing' ? <Hatch color={hue} /> : null}
          </span>
        )
      })}
      {more ? <span className="nui-blocks-more nui-t-small">+{more}</span> : null}
    </div>
  )
}

// ── Compare ──────────────────────────────────────────────────────────────────

interface ComparePin extends PinMark {
  x: number
  y: number
  side?: string
}
type Side = 'before' | 'after'
/** How long the pictures take to another region. */
const WALK_MS = 300

const pinsOf = (value: Json, side: Side): ComparePin[] =>
  (Array.isArray(value) ? value.slice(0, catalog.limits.maxCanvasPins) : []).filter(
    (n) => ((n as unknown as ComparePin)?.side === 'after' ? 'after' : 'before') === side,
  ) as unknown as ComparePin[]

/** One of the two pictures, with its notes, `at` its place in the frame: as wide as it from its top until that is known. */
function Picture({
  picture,
  fit,
  at,
  waits,
  pins,
  onShape,
}: {
  picture: Shown<string>
  fit: string
  at: Rect | null
  /** Only a part of it is to be seen: nothing is until its size says where that is. */
  waits: boolean
  pins: ComparePin[]
  onShape: (aspect: number) => void
}): ReactNode {
  if (picture.error) return <Failure code={picture.error.code} retry={picture.retry} />
  if (!picture.value) return <span className="nui-still-box" />
  return (
    <span
      className="nui-compare-picture"
      data-fit={at ? 'placed' : fit}
      style={
        at
          ? { left: at.x, top: at.y, right: 'auto', width: at.w, height: at.h }
          : { visibility: waits ? 'hidden' : undefined }
      }
    >
      <img
        src={picture.value}
        alt=""
        draggable={false}
        onLoad={(e) => {
          const { naturalWidth: w, naturalHeight: h } = e.currentTarget
          if (w && h) onShape(w / h)
        }}
      />
      {pins.map((pin, i) => (
        <span
          // biome-ignore lint/suspicious/noArrayIndexKey: notes are positional
          key={i}
          className="nui-canvas-pin"
          style={{ left: `${pin.x * 100}%`, top: `${pin.y * 100}%` }}
        >
          <PinDisc {...pin} on="picture" />
        </span>
      ))}
    </span>
  )
}

function Compare({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const { env } = useSyncExternalStore(host.subscribe, host.getState, host.getState)
  const inWidget = useContext(InWidgetContext)
  const item = useContext(ItemContext)
  const alone = inWidget || item !== null
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [bw, bh] = useBox(el)
  const before = usePicture(alone ? null : p.raw('before'))
  const after = usePicture(p.raw('after'))
  const [shapes, setShapes] = useState<Partial<Record<Side, number>>>({})
  const [at, setAt] = useState(p.num('at') ?? 0.5)
  const [glides, setGlides] = useState(false)
  const [held, setHeld] = useState(false)

  const asked = p.num('at')
  const drawn = useRef(asked)
  useEffect(() => {
    if (drawn.current === asked) return
    drawn.current = asked
    setGlides(true)
    setAt(asked ?? 0.5)
  }, [asked])

  const region = p.raw('region')
  const fit = p.en('fit') ?? 'contain'
  /** The frame that a box of w by h has room for, and the pictures in it. */
  const placeIn = (w: number, h: number | null) =>
    placeCompare([w, h], shapes, { region, fit, aspect: p.num('aspect') })
  // Another region: the pictures walk to their new places, and only then (a box that grows takes them along).
  const part = JSON.stringify(region)
  const [shown, setShown] = useState(part)
  const [walks, setWalks] = useState(false)
  if (shown !== part) {
    setShown(part)
    setWalks(true)
  }
  // biome-ignore lint/correctness/useExhaustiveDependencies: another region on the way starts the time again
  useEffect(() => {
    if (!walks) return
    const timer = setTimeout(() => setWalks(false), WALK_MS)
    return () => clearTimeout(timer)
  }, [walks, part])
  const height = p.num('height')
  const tall = height !== null || (p.num('weight') ?? 0) > 0
  const radius = p.num('radius') ?? 14
  const names: Record<Side, string | null> = { before: p.str('beforeLabel'), after: p.str('afterLabel') }
  const label = p.text('label')
  const of = { before, after }

  const frame = (w: number, h: number | null): CSSProperties => {
    const [width, height] = placeIn(w || 1, w ? h : null).frame
    if (w) return { width, height }
    return { width: '100%', aspectRatio: tall ? undefined : width / height, height: tall ? '100%' : undefined }
  }
  const picture = (side: Side, w: number, h: number | null) => (
    <Picture
      picture={of[side]}
      fit={fit}
      at={w ? placeIn(w, h)[side] : null}
      waits={readRegion(region) !== null}
      pins={pinsOf(p.raw('pins'), side)}
      onShape={(shape) => setShapes((s) => (s[side] === shape ? s : { ...s, [side]: shape }))}
    />
  )
  const attrs = { ...common(p, parent, 'nui-compare'), 'data-walks': walks || undefined }
  const room = tall && bh ? bh : null

  const named = names.before !== null || names.after !== null
  /** One of the two on its own, its name over it (side, fold); the line of a name that only the other has stays empty. */
  const apart = (side: Side, w: number, style?: CSSProperties) => {
    const name = names[side]
    const high = room && room - (named ? 26 : 0)
    return (
      <figure key={side} className="nui-compare-apart" style={{ width: w || undefined, ...style }}>
        {named ? (
          <figcaption className="nui-t-small nui-one-line" data-side={side}>
            {name}
          </figcaption>
        ) : null}
        <div className="nui-compare-frame" style={{ ...frame(w, high), borderRadius: radius }}>
          {picture(side, w, high)}
        </div>
      </figure>
    )
  }

  const { hinge } = env
  const left =
    hinge && el ? el.getBoundingClientRect().left - (el.closest('.nui-root')?.getBoundingClientRect().left ?? 0) : 0
  const bend = hinge ? hinge.at - left : 0
  if (!alone && p.bool('fold') && env.posture === 'book' && hinge && bend > 0 && bend + hinge.size < bw) {
    const end = bw - bend - hinge.size
    return (
      <section ref={setEl} {...attrs} aria-label={label} data-mode="fold">
        <div className="nui-compare-leaf" style={{ width: bend, paddingRight: 16 }}>
          {apart('before', Math.max(0, bend - 16))}
        </div>
        <div className="nui-compare-leaf" style={{ width: end, marginLeft: hinge.size, paddingLeft: 16 }}>
          {apart('after', Math.max(0, end - 16))}
        </div>
      </section>
    )
  }

  const mode = alone ? 'after' : (p.en('mode') ?? 'wipe')
  if (mode === 'side') {
    const gap = bw && bw < 600 ? 16 : 48
    const half = bw ? (bw - gap) / 2 : 0
    return (
      <section ref={setEl} {...attrs} aria-label={label} data-mode="side" style={{ ...attrs.style, gap }}>
        {apart('before', half)}
        {apart('after', half)}
      </section>
    )
  }

  const style = { ...frame(bw, room), borderRadius: radius }
  if (mode === 'wipe') {
    return (
      <section ref={setEl} {...attrs} aria-label={label} data-mode="wipe">
        <Wipe at={at} glides={glides} style={style} label={label} names={names} onAt={setAt} onGlide={setGlides}>
          {picture('before', bw, room)}
          {picture('after', bw, room)}
        </Wipe>
      </section>
    )
  }
  const side: Side = mode === 'hold' && held ? 'before' : 'after'
  return (
    <section ref={setEl} {...attrs} aria-label={label} data-mode={mode}>
      <Held style={style} label={label} onHeld={mode === 'hold' ? setHeld : null}>
        {picture(side, bw, room)}
        {names[side] && !item ? <Chip side={side}>{names[side]}</Chip> : null}
      </Held>
    </section>
  )
}

function Chip({ side, room, children }: { side: Side; room?: number; children: ReactNode }): ReactNode {
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [w] = useBox(el)
  return (
    <span
      ref={setEl}
      className="nui-compare-chip nui-t-smallStrong"
      data-side={side}
      style={{ visibility: room !== undefined && w && room < w + 24 ? 'hidden' : undefined }}
    >
      {children}
    </span>
  )
}

interface WipeProps {
  at: number
  glides: boolean
  style: CSSProperties
  label: string
  names: Record<Side, string | null>
  onAt: (at: number) => void
  onGlide: (glides: boolean) => void
  children: [ReactNode, ReactNode]
}

/** One over the other, cut at a line the person drags, or taps to. */
function Wipe({ at, glides, style, label, names, onAt, onGlide, children }: WipeProps): ReactNode {
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [w] = useBox(el)
  const from = useRef<{ x: number; moved: boolean } | null>(null)
  const go = (to: number, glide: boolean) => {
    onGlide(glide)
    onAt(Math.min(1, Math.max(0, to)))
  }
  const placeOf = (e: PointerEvent) => {
    const r = e.currentTarget.getBoundingClientRect()
    return r.width ? (e.clientX - r.left) / r.width : at
  }
  const key = (e: KeyboardEvent) => {
    const to = { ArrowLeft: at - 0.05, ArrowRight: at + 0.05, Home: 0, End: 1 }[e.key]
    if (to === undefined) return
    e.preventDefault()
    go(to, false)
  }
  const seen = Math.round(at * 100)
  const x = w ? Math.min(w - 22, Math.max(22, at * w)) : 0
  return (
    <div
      ref={setEl}
      className="nui-compare-frame nui-compare-wipe"
      style={{ ...style, '--nui-at': `${at * 100}%` } as CSSProperties}
      data-glides={glides || undefined}
      role="slider"
      tabIndex={0}
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={seen}
      aria-valuetext={`${names.before ?? 'before'} ${seen} %, ${names.after ?? 'now'} ${100 - seen} %`}
      onPointerDown={(e) => {
        from.current = { x: e.clientX, moved: false }
      }}
      onPointerMove={(e) => {
        const start = from.current
        if (!start || (!start.moved && Math.abs(e.clientX - start.x) < 4)) return
        if (!start.moved) e.currentTarget.setPointerCapture?.(e.pointerId)
        start.moved = true
        go(placeOf(e), false)
      }}
      onPointerUp={(e) => {
        if (from.current && !from.current.moved) go(placeOf(e), true)
        from.current = null
      }}
      onPointerCancel={() => {
        from.current = null
      }}
      onKeyDown={key}
    >
      {children[0]}
      <span className="nui-compare-over">{children[1]}</span>
      <span className="nui-compare-line" />
      <span className="nui-compare-knob" style={{ left: w ? x : `${at * 100}%` }}>
        <svg width="20" height="20" viewBox="0 0 20 20" aria-hidden="true">
          <path d="M7 5l-5 5 5 5M13 5l5 5-5 5" />
        </svg>
      </span>
      {names.before ? (
        <Chip side="before" room={w ? at * w : undefined}>
          {names.before}
        </Chip>
      ) : null}
      {names.after ? (
        <Chip side="after" room={w ? (1 - at) * w : undefined}>
          {names.after}
        </Chip>
      ) : null}
    </div>
  )
}

/** Only the after, and the before while it is pressed: at once with a mouse, after a moment with a finger. */
function Held({
  style,
  label,
  onHeld,
  children,
}: {
  style: CSSProperties
  label: string
  onHeld: ((held: boolean) => void) | null
  children: ReactNode
}): ReactNode {
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])
  if (!onHeld) {
    return (
      <div className="nui-compare-frame" style={style}>
        {children}
      </div>
    )
  }
  const end = () => {
    clearTimeout(timer.current)
    onHeld(false)
  }
  const isKey = (e: KeyboardEvent) => e.key === ' ' || e.key === 'Enter'
  return (
    <button
      type="button"
      className="nui-compare-frame nui-compare-hold"
      style={style}
      aria-label={label}
      onPointerDown={(e) => {
        if (e.pointerType === 'mouse') onHeld(true)
        else timer.current = setTimeout(() => onHeld(true), 150)
      }}
      onPointerUp={end}
      onPointerLeave={end}
      onPointerCancel={end}
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={(e) => isKey(e) && onHeld(true)}
      onKeyUp={(e) => isKey(e) && end()}
      onBlur={end}
    >
      {children}
    </button>
  )
}

export const PIECES_COMPONENTS: Record<string, NodeComponent> = { Compare, Blocks, Pin }
