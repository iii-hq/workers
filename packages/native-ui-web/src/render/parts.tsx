/**
 * Catalogue 8, things made of parts: Ring, Road, Tiles and Spine, the Blocks that speak their language, and what a
 * Timeline draws with it too (a state's colour, the lines of what is being done, who is on it, the days). The rules are
 * catalog.json's `parts`, the arithmetic is the SDK's own (`@iii-dev/native-ui/parts`).
 */

import {
  type ArcIn,
  arcAt,
  blockCorner,
  blockGap,
  countsOf,
  LARGE_RING,
  type LayoutIn,
  layoutAt,
  middleOf,
  type PartIn,
  type PartState,
  type PlacedTile,
  placeRing,
  placeRoad,
  placeTiles,
  type RingPart,
  STATES,
  stateOf,
} from '@iii-dev/native-ui/parts'
import {
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { catalog, type Json } from '../host/catalog'
import {
  type CommonAttrs,
  common,
  hueColor,
  Icon,
  InWidgetContext,
  ItemContext,
  ParentContext,
  subscribed,
  toneColor,
  useFire,
  useHost,
} from './core'
import { useBox } from './files'
import { useTextWidth } from './measure'
import { type NodeComponent, type NodeProps, NodeView } from './node'
import { AvatarFace } from './rich'

// ── parts.colors ─────────────────────────────────────────────────────────────

/** A piece's hue: `none`, a missing and an unknown one are the muted tone. */
export const hueOf = (hue: string | null | undefined): string => hueColor(hue) ?? 'var(--nui-muted)'
/** `color` at `percent` % over what the node stands on: a paint of its own, so two that touch never mix. */
export const over = (color: string, percent: number): string =>
  `color-mix(in srgb, ${color} ${percent}%, var(--nui-ground))`
/** What a state is painted in; `tinted`: where all of it is todo it still shows whose it is (an arc, a capsule). */
export function stateFill(state: PartState, color: string, tinted = false): string {
  if (state === 'done') return color
  if (state === 'review') return over(color, 52)
  if (state === 'doing' || tinted) return over(color, 22)
  return 'var(--nui-track)'
}
/** The lines of what is being done, over its fill: they stand still. */
export function Lines({ color }: { color: string }): ReactNode {
  return <span className="nui-lines" style={{ color }} />
}
/** A tone as a colour, null for none, `default` and one that isn't known. */
export const toneOf = (tone: unknown): string | null =>
  typeof tone === 'string' && tone !== 'default' && catalog.enums.tone.includes(tone) ? toneColor(tone) : null

const WORDS: Record<PartState, string> = {
  done: 'done',
  review: 'in review',
  doing: 'in progress',
  todo: 'to do',
}
/** parts.reader: 7 done, 1 in review, 3 in progress, 1 to do; those of 0 left out. */
export function countsInWords(parts: Json | undefined, total?: Json): string {
  const counts = countsOf(parts as PartIn[] | null, total as number | null)
  return STATES.filter((s) => counts[s] > 0)
    .map((s) => `${Number(counts[s].toFixed(2))} ${WORDS[s]}`)
    .join(', ')
}

// ── parts.marks, parts.live, parts.faces ─────────────────────────────────────

/** The day it should be done, its middle at `left` and at the middle of what holds it (or at `top`). */
export function Diamond({ left, top, size = 9 }: { left?: number; top?: number; size?: number }): ReactNode {
  return <span className="nui-due" style={{ left, top, width: size, height: size, margin: -size / 2 }} />
}
/** The day it will be done. */
export function Disc({
  left,
  top,
  color,
  size = 10,
}: {
  left?: number
  top?: number
  color: string
  size?: number
}): ReactNode {
  return (
    <span
      className="nui-lands"
      style={{ left, top, width: size, height: size, margin: -size / 2, background: color }}
    />
  )
}

/** Somebody is on it now, in the middle of a block `height` tall. */
export function Live({ height }: { height: number }): ReactNode {
  if (height < 8) return null
  const size = Math.min(8, height * 0.4)
  return (
    <span
      className="nui-live"
      style={{ width: size, height: size, margin: -size / 2, boxShadow: `0 0 0 ${size / 4}px var(--nui-ground)` }}
    />
  )
}

export interface Who {
  name: string
  icon?: string
  hue?: string
  image?: string
}
export const whoOf = (value: unknown): Who[] =>
  (Array.isArray(value) ? value : []).filter((f) => typeof f?.name === 'string' && f.name) as Who[]

/** Who is on it: each of `size`, a third over the one before, at most `most`, then how many more. */
export function Faces({
  who,
  size,
  most = 3,
  ink,
}: {
  who: Who[]
  size: number
  most?: number
  /** Of the +N, where muted can't be read. */
  ink?: string
}): ReactNode {
  const more = who.length - most
  return (
    <span className="nui-faces" style={{ height: size }}>
      {who.slice(0, most).map((f, i) => (
        <span
          // biome-ignore lint/suspicious/noArrayIndexKey: two people can have one name
          key={i}
          className="nui-who"
          style={{ width: size, height: size, marginInlineStart: i ? -size / 3 : undefined }}
        >
          <AvatarFace name={f.name} icon={f.icon} hue={f.hue} image={f.image} size={size} />
        </span>
      ))}
      {more > 0 ? (
        <span className="nui-t-micro nui-keepcase nui-who-more" style={ink ? { color: ink, opacity: 0.8 } : undefined}>
          +{more}
        </span>
      ) : null}
    </span>
  )
}

// ── What the pieces share ────────────────────────────────────────────────────

const still = () => typeof matchMedia !== 'function' || matchMedia('(prefers-reduced-motion: reduce)').matches

/** parts.motion: numbers by name that go to new ones in 300 ms, slowing down; one that wasn't there is there at once. */
function useGlide(target: Record<string, number>): Record<string, number> {
  const key = JSON.stringify(target)
  const [shown, setShown] = useState(target)
  const last = useRef({ key, shown: target })
  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` is the target
  useEffect(() => {
    if (last.current.key === key) return
    const from = last.current.shown
    const put = (value: Record<string, number>) => {
      last.current = { key, shown: value }
      setShown(value)
    }
    if (still()) return put(target)
    last.current.key = key
    const began = performance.now()
    let frame = requestAnimationFrame(function step(at) {
      const t = Math.min(1, Math.max(0, (at - began) / 300))
      const k = 1 - (1 - t) ** 3
      put(Object.fromEntries(Object.entries(target).map(([n, v]) => [n, (from[n] ?? v) + (v - (from[n] ?? v)) * k])))
      if (t < 1) frame = requestAnimationFrame(step)
    })
    return () => cancelAnimationFrame(frame)
  }, [key])
  // What was just taken out or put in shows at once, whatever is still on its way.
  return Object.fromEntries(Object.entries(target).map(([n, v]) => [n, shown[n] ?? v]))
}

export interface Held {
  x: number
  y: number
  text: string
}
/** The readout of what is under the pointer, or under a finger that rests 150 ms. */
export function useReadout(say: (e: PointerEvent) => string | null): {
  held: Held | null
  handlers: Pick<React.DOMAttributes<HTMLElement>, 'onPointerDown' | 'onPointerMove' | 'onPointerLeave' | 'onPointerUp'>
} {
  const [held, setHeld] = useState<Held | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])
  const show = (e: PointerEvent) => {
    const text = say(e)
    const r = e.currentTarget.getBoundingClientRect()
    setHeld(text ? { x: e.clientX - r.left, y: e.clientY - r.top, text } : null)
  }
  const end = () => {
    clearTimeout(timer.current)
    setHeld(null)
  }
  return {
    held,
    handlers: {
      onPointerDown: (e) => {
        if (e.pointerType === 'mouse') return
        const at = { ...e, currentTarget: e.currentTarget } as PointerEvent
        timer.current = setTimeout(() => show(at), 150)
      },
      onPointerMove: (e) => {
        if (e.pointerType === 'mouse' || held) show(e)
      },
      onPointerLeave: end,
      onPointerUp: (e) => {
        if (e.pointerType !== 'mouse') end()
      },
    },
  }
}
export function Readout({ held, width }: { held: Held | null; width: number }): ReactNode {
  if (!held) return null
  const side: CSSProperties = held.x > width / 2 ? { right: width - held.x + 8 } : { left: held.x + 8 }
  return (
    <div className="nui-chart-bubble nui-readout nui-t-small" style={{ ...side, top: held.y + 12 }} aria-hidden="true">
      {held.text}
    </div>
  )
}

export const isTap = (e: KeyboardEvent): boolean => e.key === 'Enter' || e.key === ' '

/** A child that is one of `parts.select`'s for a screen reader: said, and pressed, without being seen. */
export function Said({ text, selected, onPick }: { text: string; selected?: boolean; onPick?: () => void }): ReactNode {
  if (!onPick) return <span className="nui-sr">{text}</span>
  return (
    <button
      type="button"
      className="nui-sr"
      tabIndex={-1}
      aria-pressed={selected}
      onClick={(e) => {
        e.stopPropagation()
        onPick()
      }}
    >
      {text}
    </button>
  )
}

export const say = (...words: (string | null | undefined | false)[]): string => words.filter(Boolean).join(', ')

// ── Ring ─────────────────────────────────────────────────────────────────────

interface Arc extends ArcIn {
  label?: string
}

/** A stretch of a line of radius `R`, `thick`, from turn `from` to `to`; `ends`: which end is round, inside the stretch. */
function band(c: number, R: number, thick: number, from: number, to: number, ends: [boolean, boolean]): string {
  const cap = thick / 2 / (2 * Math.PI * R)
  let a = from + (ends[0] ? cap : 0)
  let b = to - (ends[1] ? cap : 0)
  if (b < a) a = b = ends[0] && ends[1] ? (a + b) / 2 : ends[0] ? to : from
  const at = (r: number, turn: number) => {
    const t = turn * 2 * Math.PI
    return `${(c + r * Math.sin(t)).toFixed(3)} ${(c - r * Math.cos(t)).toFixed(3)}`
  }
  const [out, inn] = [R + thick / 2, R - thick / 2]
  const half = thick / 2
  const large = b - a > 0.5 ? 1 : 0
  const corner = (r: number, turn: number, round: boolean) =>
    round ? `A${half} ${half} 0 0 1 ${at(r, turn)}` : `L${at(r, turn)}`
  if (b - a >= 0.9999) {
    const circle = (r: number, sweep: number) =>
      `M${at(r, 0)}A${r} ${r} 0 0 ${sweep} ${at(r, 0.5)}A${r} ${r} 0 0 ${sweep} ${at(r, 0)}Z`
    return circle(out, 1) + circle(inn, 0)
  }
  return `M${at(out, a)}A${out} ${out} 0 ${large} 1 ${at(out, b)}${corner(inn, b, ends[1])}A${inn} ${inn} 0 ${large} 0 ${at(inn, a)}${corner(out, a, ends[0])}Z`
}

function RingLine({
  c,
  R,
  thick,
  parts,
  color,
  lines,
}: {
  c: number
  R: number
  thick: number
  parts: RingPart[]
  color: string
  lines: string
}): ReactNode {
  return parts.map((part) => {
    const d = band(c, R, thick, part.from, part.to, part.ends)
    return (
      <g key={part.state} data-state={part.state}>
        <path d={d} style={{ fill: stateFill(part.state, color, true) }} />
        {part.state === 'doing' ? <path d={d} fill={`url(#${lines})`} /> : null}
      </g>
    )
  })
}

/** The lines of doing, for what is drawn as SVG. */
function LinesPattern({ id, color }: { id: string; color: string }): ReactNode {
  return (
    <pattern id={id} width={4.4} height={4.4} patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
      <rect width={1.6} height={4.4} style={{ fill: color }} />
    </pattern>
  )
}

/** The weights of a ring's whole and of each arc, by name, so that they can glide to new ones. */
function ringNumbers(parts: Json, total: number | null, arcs: Arc[] | null): Record<string, number> {
  const out: Record<string, number> = {}
  const put = (name: string, p: Json | undefined, t: number | null | undefined) => {
    const counts = countsOf(p as PartIn[] | null, t)
    for (const s of STATES) out[`${name} ${s}`] = counts[s]
  }
  put('*', parts, total)
  for (const a of arcs ?? []) {
    put(`arc:${a.id}`, a.parts as Json, a.total)
    if (typeof a.value === 'number') out[`arc:${a.id} value`] = Math.max(0, a.value)
  }
  return out
}
const partsFrom = (numbers: Record<string, number>, name: string) =>
  STATES.map((state) => ({ state, value: numbers[`${name} ${state}`] ?? 0 }))

function Ring({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const measure = useTextWidth()
  const inRow = useContext(ItemContext) !== null
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [bw, bh] = useBox(el)
  const id = `nui-ring-${useId().replace(/[^\w-]/g, '')}`
  const [focus, setFocus] = useState<string | null>(null)

  const own = p.num('size') ?? 96
  const given = { w: p.num('width'), h: p.num('height'), weight: p.num('weight') ?? 0 }
  const boxed = given.w !== null || given.h !== null || given.weight > 0
  // With one of its sides said, the other is as long.
  const square = boxed && given.h === null && !(given.weight > 0 && parent === 'column')
  const width = !boxed ? own : bw && bh ? Math.min(bw, bh) : Math.min(given.w || own, given.h || own)

  const raw = p.raw('arcs')
  const most = catalog.limits.maxRingArcs
  const arcs = useMemo(
    () =>
      Array.isArray(raw) ? (raw as unknown as Arc[]).filter((a) => typeof a?.id === 'string').slice(0, most) : null,
    [raw, most],
  )
  const numbers = useGlide(ringNumbers(p.raw('parts'), p.num('total'), arcs))
  const selected = arcs?.some((a) => a.id === p.str('selected')) ? p.str('selected') : null
  const ring = placeRing(
    width,
    {
      parts: partsFrom(numbers, '*'),
      arcs:
        arcs?.map((a) => ({
          id: a.id,
          tone: toneOf(a.tone) ? a.tone : undefined,
          n: a.n,
          parts: partsFrom(numbers, `arc:${a.id}`),
          value: numbers[`arc:${a.id} value`],
        })) ?? null,
      numbers: p.bool('numbers'),
      selected,
    },
    most,
  )
  const { z } = ring
  const c = z / 2
  const color = hueOf(p.en('hue'))

  const text = p.str('text') ?? ''
  const unit = p.str('unit') ?? ''
  const detail = p.str('detail') ?? ''
  const small = z >= LARGE_RING ? 'body' : 'small'
  const middle = middleOf(ring, {
    text: measure(text, 'number'),
    unit: measure(unit, 'number'),
    detail: detail ? [measure(detail, small), small === 'body' ? 20 : 16] : null,
  })

  const live = subscribed(p, 'select') && !inRow
  const send = (arc: string | null) => fire(p.node, 'select', [arc])
  const under = (e: MouseEvent | PointerEvent) => {
    const r = e.currentTarget.getBoundingClientRect()
    return arcAt(ring, e.clientX - r.left - r.width / 2, e.clientY - r.top - r.height / 2)
  }
  const wordsOf = (a: Arc) =>
    say(a.label, countsInWords(a.parts as Json, a.total), !!toneOf(a.tone) && a.tone === 'attention' && 'waits for you')
  const { held, handlers } = useReadout((e) => arcs?.find((a) => a.id === under(e))?.label ?? null)
  const onKeyDown = (e: KeyboardEvent) => {
    const all = arcs ?? []
    const at = all.findIndex((a) => a.id === (focus ?? selected))
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key]
    if (step && all.length) setFocus(all[at < 0 ? 0 : (at + step + all.length) % all.length].id)
    else if (isTap(e)) send(focus ?? selected ?? all[0]?.id ?? null)
    else if (e.key === 'Escape' && selected !== null) send(null)
    else return
    e.preventDefault()
    e.stopPropagation()
  }

  const attrs: CommonAttrs = common(p, parent, 'nui-ring', {
    ...(boxed ? null : { width: own, height: own }),
    ...(square ? { aspectRatio: '1', maxHeight: 320 } : null),
  })
  const quiet = (arc: string) => (selected !== null && arc !== selected ? 0.35 : undefined)
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: a group that takes the taps of what it draws, or a picture
    // biome-ignore lint/a11y/useAriaPropsSupportedByRole: its role is one of those two
    <div
      ref={setEl}
      {...attrs}
      role={live ? 'group' : 'img'}
      aria-label={p.text('label')}
      data-select={live || undefined}
      tabIndex={live ? 0 : undefined}
      onClick={
        live
          ? (e) => {
              e.stopPropagation()
              send(under(e))
            }
          : undefined
      }
      onKeyDown={live ? onKeyDown : undefined}
      onFocus={live ? () => setFocus(selected ?? arcs?.[0]?.id ?? null) : undefined}
      onBlur={live ? () => setFocus(null) : undefined}
      {...handlers}
    >
      <div className="nui-ring-dial" style={{ width: z, height: z }}>
        <svg width={z} height={z} viewBox={`0 0 ${z} ${z}`} aria-hidden="true" focusable="false">
          <defs>
            <LinesPattern id={id} color={color} />
          </defs>
          <circle className="nui-ring-track" cx={c} cy={c} r={ring.r} strokeWidth={ring.v} />
          <RingLine c={c} R={ring.r} thick={ring.v} parts={ring.inside} color={color} lines={id} />
          {ring.arcs && !ring.arcs.length ? (
            <circle
              className="nui-ring-none"
              cx={c}
              cy={c}
              r={ring.R}
              pathLength={7 * Math.round((2 * Math.PI * ring.R) / 7)}
            />
          ) : null}
          {ring.arcs?.map((a) => {
            const tone = toneOf(a.tone)
            const line = band(c, ring.R, ring.w, a.from, a.to, [ring.arcs?.length !== 1, ring.arcs?.length !== 1])
            const turn = a.mid * 2 * Math.PI
            return (
              <g key={a.id} className="nui-ring-arc" data-arc={a.id} style={{ opacity: quiet(a.id) }}>
                {a.dot ? (
                  <circle
                    cx={c + ring.R * Math.sin(turn)}
                    cy={c - ring.R * Math.cos(turn)}
                    r={ring.w / 2}
                    style={{ fill: tone ?? stateFill(a.dot, color, true) }}
                  />
                ) : (
                  <>
                    <path d={line} style={{ fill: tone ?? stateFill('todo', color, true) }} />
                    <RingLine c={c} R={ring.R} thick={ring.w} parts={a.parts} color={color} lines={id} />
                  </>
                )}
                {focus === a.id ? <path className="nui-ring-focus" d={line} /> : null}
              </g>
            )
          })}
          {ring.chips.map((chip) => {
            const turn = chip.at * 2 * Math.PI
            const [x, y] = [c + ring.R * Math.sin(turn), c - ring.R * Math.cos(turn)]
            const ink = toneOf(arcs?.find((a) => a.id === chip.id)?.tone) ?? color
            return (
              <g key={chip.id} className="nui-ring-chip" style={{ opacity: quiet(chip.id) }}>
                <circle cx={x} cy={y} r={ring.chip / 2} style={{ fill: 'var(--nui-ground)' }} />
                <circle cx={x} cy={y} r={ring.chip / 2 - 1} fill="none" strokeWidth={2} style={{ stroke: ink }} />
                <text
                  x={x}
                  y={y}
                  textAnchor="middle"
                  dominantBaseline="central"
                  fontSize={(ring.chip / 2) * (chip.n > 99 ? 0.78 : 1)}
                  style={{ fill: 'var(--nui-text)' }}
                >
                  {chip.n}
                </text>
              </g>
            )
          })}
        </svg>
        {middle.size ? (
          <div className="nui-ring-middle" aria-hidden="true">
            <span className="nui-ring-text" style={{ fontSize: middle.size, lineHeight: 1 }}>
              {text}
              {unit ? <span className="nui-ring-unit">{unit}</span> : null}
            </span>
            {middle.detail ? <span className={`nui-t-${small} nui-ring-detail`}>{detail}</span> : null}
          </div>
        ) : null}
      </div>
      {arcs?.map((a) => (
        <Said key={a.id} text={wordsOf(a)} selected={a.id === selected} onPick={live ? () => send(a.id) : undefined} />
      ))}
      <Readout held={held} width={bw} />
    </div>
  )
}

// ── Road ─────────────────────────────────────────────────────────────────────

const LINE = 16
/**
 * Where the words under a Road stand: each centred under its mark and inside the node; two nearer than 10 to each other
 * move apart evenly, as far as the edges let them, and when they don't fit side by side `due` is cut.
 */
export function placeWords(
  width: number,
  due: { x: number; w: number } | null,
  lands: { x: number; w: number } | null,
): { due: [left: number, width: number] | null; lands: [left: number, width: number] | null } {
  const alone = (it: { x: number; w: number }): [number, number] => {
    const w = Math.min(it.w, width)
    return [Math.min(width - w, Math.max(0, it.x - w / 2)), w]
  }
  if (!due || !lands) return { due: due && alone(due), lands: lands && alone(lands) }
  const [d, l] = [alone(due), alone(lands)]
  const [a, b] = due.x <= lands.x ? [d, l] : [l, d]
  if (a[1] + 10 + b[1] > width) {
    d[1] = Math.max(0, width - 10 - l[1])
    a[0] = 0
    b[0] = width - b[1]
    return { due: d, lands: l }
  }
  const short = a[0] + a[1] + 10 - b[0]
  if (short > 0) {
    a[0] -= short / 2
    b[0] += short / 2
    if (a[0] < 0) {
      b[0] -= a[0]
      a[0] = 0
    }
    const past = b[0] + b[1] - width
    if (past > 0) {
      b[0] -= past
      a[0] -= past
    }
  }
  return { due: d, lands: l }
}

/** The host's clock, at each minute: null while nothing follows it. */
export function useClock(on: boolean): number {
  const host = useHost()
  const [now, setNow] = useState(() => host.clock())
  // biome-ignore lint/correctness/useExhaustiveDependencies: each minute sets the next one's timer
  useEffect(() => {
    if (!on) return
    const timer = setTimeout(() => setNow(host.clock()), 60_050 - (host.clock() % 60_000))
    return () => clearTimeout(timer)
  }, [on, now, host])
  return now
}

function Road({ p, parent }: NodeProps): ReactNode {
  const measure = useTextWidth()
  const [el, setEl] = useState<HTMLElement | null>(null)
  const w = useBox(el)[0] || 320
  const now = useClock(true)
  const days = { from: p.num('from'), due: p.num('due'), lands: p.num('lands'), now }
  const road = placeRoad(w, days)
  const raw = p.raw('words') as Record<string, Json> | null
  const word = (name: string, there = true) => {
    const v = there && raw && typeof raw === 'object' ? raw[name] : null
    return typeof v === 'string' && v ? v : null
  }
  const words = {
    now: word('now'),
    due: word('due', days.due !== null),
    lands: word('lands', days.lands !== null),
  }
  const color = hueOf(p.en('hue'))
  const tone =
    road.how === 'late' ? toneColor('attention') : road.how === 'early' ? 'var(--nui-success)' : 'var(--nui-text)'
  const landsInk =
    road.how === 'late' ? toneColor('attention') : road.how === 'early' ? toneColor('success') : 'var(--nui-text)'
  const wide = (text: string | null, x: number | null) => (text ? { x: x ?? w, w: measure(text, 'small') + 1 } : null)
  // On the day it is due the diamond stands for both.
  const under = placeWords(w, wide(words.due, road.due), wide(words.lands, road.lands ?? road.due))
  const top = words.now ? LINE + 3 : 0
  const tall = top + 12 + (words.due || words.lands ? 7 + LINE : 0)
  const nowWide = words.now ? Math.min(w, measure(words.now, 'small') + 1) : 0
  const put = (name: 'due' | 'lands') => {
    const at = under[name]
    return at ? (
      <span
        className="nui-t-small nui-road-word"
        data-word={name}
        style={{ left: at[0], width: at[1], top: top + 19, color: name === 'lands' ? landsInk : undefined }}
      >
        {words[name]}
      </span>
    ) : null
  }
  const dash = road.dash
  return (
    <div ref={setEl} {...common(p, parent, 'nui-road', { height: tall })} role="img" aria-label={p.text('label')}>
      {words.now ? (
        <span
          className="nui-t-small nui-road-word"
          data-word="now"
          style={{ left: Math.min(w - nowWide, Math.max(0, road.now - nowWide / 2)), width: nowWide, top: 0 }}
        >
          {words.now}
        </span>
      ) : null}
      <div className="nui-road-strip" style={{ top }}>
        <span
          className="nui-road-line"
          style={{ left: 0, width: dash ? dash[0] : w, background: 'var(--nui-elevated)' }}
        />
        {dash ? (
          <>
            <span
              className="nui-road-line"
              style={{ left: dash[1], width: w - dash[1], background: 'var(--nui-elevated)' }}
            />
            <span
              className="nui-road-line nui-dashes"
              style={{ left: dash[0], width: dash[1] - dash[0], color: tone }}
            />
          </>
        ) : null}
        <span className="nui-road-line nui-glides" style={{ left: 0, width: road.hue, background: color }} />
        {road.lands !== null ? <Disc left={road.lands} color={tone} /> : null}
        {road.due !== null ? <Diamond left={road.due} /> : null}
        <span className="nui-road-now" style={{ left: road.now - 1 }} />
      </div>
      {put('due')}
      {put('lands')}
    </div>
  )
}

// ── Blocks that speak the language of parts ──────────────────────────────────

export interface PartBlock {
  state?: string
  w?: number
  hue?: string
  id?: string
  ask?: boolean
  live?: boolean
  label?: string
  /** Who is on it, on a Timeline. */
  who?: Json
}

/** What a tap at `x`, `y` takes: the box under it, else the nearest within 24. */
export function nearest<T>(
  all: { it: T; box: [x: number, y: number, w: number, h: number] }[],
  x: number,
  y: number,
): T | null {
  let best: T | null = null
  let least = 24
  for (const { it, box } of all) {
    const far = Math.hypot(Math.max(box[0] - x, 0, x - box[0] - box[2]), Math.max(box[1] - y, 0, y - box[1] - box[3]))
    if (far < least || (far === 0 && best === null)) {
      best = it
      least = far
    }
  }
  return best
}

const LEAST_BLOCK = 6

export interface PlacedBlocks {
  boxes: [x: number, y: number, w: number, h: number][]
  height: number
}
/** Where the first `count` blocks go: `side` tall in a line that shares the width, or squares on as many rows as it takes. */
function placeBlocks(
  items: PartBlock[],
  room: number,
  form: { size: string; height: number; gap: number; one: number; shares: boolean },
): PlacedBlocks {
  const wide = (b: PartBlock) => Math.min(4, Math.max(1, Number.isInteger(b.w) ? (b.w as number) : 1))
  const { size, height, gap, one } = form
  if (size === 'square') {
    const n = Math.max(1, Math.floor((room + gap) / (height + gap)))
    const boxes = items.map((_, i): [number, number, number, number] => [
      (i % n) * (height + gap),
      Math.floor(i / n) * (height + gap),
      height,
      height,
    ])
    return { boxes, height: Math.ceil(items.length / n) * (height + gap) - (items.length ? gap : 0) }
  }
  const all = items.reduce((sum, b) => sum + wide(b), 0)
  const unit = form.shares ? (room - gap * (items.length - 1)) / all : one
  let x = 0
  const boxes = items.map((b): [number, number, number, number] => {
    const w = wide(b) * unit + (form.shares ? 0 : (wide(b) - 1) * gap)
    const at = x
    x += w + gap
    return [at, 0, w, height]
  })
  return { boxes, height }
}

export function PartBlocks({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const inRow = useContext(ItemContext) !== null
  const measure = useTextWidth()
  const [el, setEl] = useState<HTMLElement | null>(null)
  const room = useBox(el)[0] || 320
  const [focus, setFocus] = useState<number | null>(null)
  const raw = p.raw('items')
  const items = (Array.isArray(raw) ? raw : []).filter((b) => b && typeof b === 'object') as PartBlock[]
  const size = p.en('size') ?? 'line'
  const tall = p.num('height')
  const given = tall !== null && tall > 0 ? tall : null
  const height =
    size === 'square'
      ? Math.min(64, Math.max(LEAST_BLOCK, p.num('side') ?? 22))
      : (given ?? (size === 'tile' ? 64 : 14))
  const inked = p.raw('hue') === null && size !== 'square'
  const form = {
    size,
    height,
    gap: size === 'tile' ? 4 : inked ? 3 : blockGap(height),
    one: (26 * height) / 64,
    shares: size === 'line' || p.num('width') !== null,
  }
  const plus = (n: number) => 4 + measure(`+${n}`, 'small')
  let shown = items.slice(0, catalog.limits.maxBlocks)
  let placed = placeBlocks(shown, room, form)
  const fits = () => {
    const more = items.length - shown.length
    const last = placed.boxes.at(-1)
    if (!last) return true
    if (size === 'square') {
      if (given !== null && placed.height > given + 0.5) return false
      return !more || last[0] + last[2] + plus(more) <= room + 0.5
    }
    return form.shares
      ? last[2] / Math.max(1, Math.min(4, shown.at(-1)?.w ?? 1)) >= LEAST_BLOCK - 0.01
      : last[0] + last[2] + (more ? plus(more) : 0) <= room + 0.5
  }
  const lay = () => {
    const more = items.length - shown.length
    placed = placeBlocks(shown, form.shares && size !== 'square' && more ? room - plus(more) : room, form)
  }
  lay()
  while (shown.length && !fits()) {
    shown = shown.slice(0, -1)
    lay()
  }
  const more = items.length - shown.length
  const hue = p.en('hue')
  const corner = size === 'tile' ? 4 : inked ? 2 : blockCorner(height)
  const selected = p.str('selected')
  const live = subscribed(p, 'select') && !inRow
  const ids = shown.flatMap((b, i) => (typeof b.id === 'string' ? [i] : []))
  const under = (e: MouseEvent | PointerEvent, some: number[]) => {
    const r = e.currentTarget.getBoundingClientRect()
    return nearest(
      some.map((i) => ({ it: i, box: placed.boxes[i] })),
      e.clientX - r.left,
      e.clientY - r.top,
    )
  }
  const { held, handlers } = useReadout((e) => {
    const i = under(
      e,
      shown.map((_, k) => k),
    )
    return i === null ? null : (shown[i].label ?? null)
  })
  const send = (i: number | null) => i !== null && fire(p.node, 'select', [shown[i].id as string])
  const onKeyDown = (e: KeyboardEvent) => {
    const at = focus === null ? -1 : ids.indexOf(focus)
    if (isTap(e) && focus !== null) send(focus)
    else if ((e.key === 'ArrowRight' || e.key === 'ArrowLeft') && ids.length)
      setFocus(ids[Math.min(ids.length - 1, Math.max(0, at + (e.key === 'ArrowRight' ? 1 : -1)))])
    else if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && focus !== null && placed.height > height) {
      const [x, y] = placed.boxes[focus]
      const to = y + (e.key === 'ArrowDown' ? 1 : -1) * (height + form.gap)
      const row = ids.filter((i) => Math.abs(placed.boxes[i][1] - to) < 1)
      if (row.length)
        setFocus(row.reduce((a, b) => (Math.abs(placed.boxes[b][0] - x) < Math.abs(placed.boxes[a][0] - x) ? b : a)))
    } else return
    e.preventDefault()
    e.stopPropagation()
  }
  // Beside other things it is as wide as its blocks in one row, and no wider than there is room.
  const inOne = placeBlocks(items.slice(0, catalog.limits.maxBlocks), Number.MAX_SAFE_INTEGER, form).boxes.at(-1)
  const own =
    parent === 'row' && !form.shares && !(p.num('weight') ?? 0) && inOne
      ? { width: inOne[0] + inOne[2], flexShrink: 1 }
      : null
  const words = (b: PartBlock) => say(b.label, WORDS[stateOf(b.state ?? 'done')], b.ask && 'waits for you')
  const last = placed.boxes.at(-1)
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: a group that takes the taps of what it draws, or a picture
    // biome-ignore lint/a11y/useAriaPropsSupportedByRole: its role is one of those two
    <div
      ref={setEl}
      {...common(p, parent, 'nui-parts', { height: given ?? placed.height, ...own })}
      role={live ? 'group' : 'img'}
      aria-label={p.text('label')}
      data-select={live || undefined}
      tabIndex={live && ids.length ? 0 : undefined}
      onClick={
        live
          ? (e) => {
              const i = under(e, ids)
              if (i === null) return
              e.stopPropagation()
              send(i)
            }
          : undefined
      }
      onKeyDown={live ? onKeyDown : undefined}
      onFocus={live ? () => setFocus(ids.find((i) => shown[i].id === selected) ?? ids[0] ?? null) : undefined}
      onBlur={live ? () => setFocus(null) : undefined}
      {...handlers}
    >
      {shown.map((b, i) => (
        <PartBlockBox
          // biome-ignore lint/suspicious/noArrayIndexKey: blocks are positional, and nothing keeps two from having one id
          key={`at ${i}`}
          block={b}
          box={placed.boxes[i]}
          corner={corner}
          color={hueOf(b.hue ?? hue)}
          inked={inked}
          selected={b.id !== undefined && b.id === selected}
          focused={focus === i}
        />
      ))}
      {more ? (
        <span
          className="nui-t-small nui-parts-more"
          style={{ left: last ? last[0] + last[2] + 4 : 0, top: (last?.[1] ?? 0) + height / 2 }}
        >
          +{more}
        </span>
      ) : null}
      {live
        ? ids.map((i) => (
            <Said key={i} text={words(shown[i])} selected={shown[i].id === selected} onPick={() => send(i)} />
          ))
        : null}
      <Readout held={held} width={room} />
    </div>
  )
}

/** What is being drawn (surface.hatch): lines at 45° in the ink, or in `color`, that move to the right; quiet on a board. */
export function Hatch({ color, board }: { color?: string | null; board?: boolean }): ReactNode {
  return <span className="nui-hatch" data-on={board ? 'board' : undefined} style={color ? { color } : undefined} />
}

/** One block, coloured as parts.colors says; a missing state is done, as in catalogue 7. */
export function PartBlockBox({
  block,
  box,
  corner,
  color,
  selected,
  focused,
  who,
  inked,
}: {
  block: PartBlock
  box: [x: number, y: number, w: number, h: number]
  corner: number
  color: string
  selected?: boolean
  focused?: boolean
  who?: ReactNode
  /** As catalogue 7 draws one with no hue: its lines move, what is to do is an outline, and `past` is one more state. */
  inked?: boolean
}): ReactNode {
  const state = blockState(block.state)
  const hue = block.state === 'past' ? null : hueColor(block.hue)
  const ink = hue ?? 'var(--nui-text)'
  const fill =
    state === 'done'
      ? `color-mix(in srgb, ${ink} ${block.state === 'past' ? 35 : 100}%, transparent)`
      : state === 'review'
        ? stateFill('review', ink)
        : undefined
  const [left, top, width, height] = box
  return (
    <span
      className="nui-part"
      data-state={state}
      data-line={selected ? 'selected' : block.ask ? 'ask' : undefined}
      data-short={height < 20 || undefined}
      data-focus={focused || undefined}
      data-block={block.id}
      data-inked={inked || undefined}
      style={{
        ...{ left, top, width, height, borderRadius: corner },
        background: inked ? fill : stateFill(state, color),
      }}
    >
      {state !== 'doing' ? null : inked ? <Hatch color={hue} /> : <Lines color={color} />}
      {who ?? (block.live ? <Live height={height} /> : null)}
    </span>
  )
}
const blockState = (name: string | undefined): PartState =>
  name === undefined || !catalog.enums.blockState.includes(name) ? 'done' : stateOf(name)

// ── Spine ────────────────────────────────────────────────────────────────────

interface SpineRow {
  label?: string
  detail?: string
  mark?: string
  tone?: string
}
const MARK_WORDS: Record<string, string> = { due: 'due', done: 'done', ask: 'waits for you', now: 'now' }

function SpineMark({ mark }: { mark: string }): ReactNode {
  if (mark === 'done')
    return (
      <span className="nui-spine-done">
        <Icon name="circle-check" size={20} color="var(--nui-success)" />
      </span>
    )
  if (mark === 'ask') return <Disc color={toneColor('attention')} />
  if (mark === 'dot') return <Disc color="var(--nui-muted)" size={8} />
  return <Diamond size={11} />
}

function SpineStop({
  item,
  child,
  words,
  gap,
  first,
  last,
}: {
  item: SpineRow | null
  child: number
  words: number
  gap: number
  first: boolean
  last: boolean
}): ReactNode {
  const [el, setEl] = useState<HTMLElement | null>(null)
  const tall = useBox(el)[1]
  const mark = !item ? 'dot' : catalog.enums.spineMark.includes(item.mark ?? '') ? (item.mark as string) : 'due'
  const label = typeof item?.label === 'string' ? item.label : ''
  const detail = typeof item?.detail === 'string' ? item.detail : ''
  const said = say(label, detail, MARK_WORDS[mark])
  const lines = (label ? LINE : 0) + (detail ? LINE : 0)
  const m = mark === 'now' ? Math.max(13, tall / 2) : Math.max(lines / 2, Math.min(22, tall ? tall / 2 : 22))
  const content = (
    <div className="nui-spine-child nui-stretch" ref={setEl}>
      <NodeView id={child} />
    </div>
  )
  // From the first row's middle to the last one's, over the gaps.
  const [from, to] = [first ? m : -gap, last ? { height: m + gap } : { bottom: 0 }]
  const rail = first && last ? null : <span className="nui-spine-rail" style={{ left: words + 11, top: from, ...to }} />
  const spoken = <span className="nui-sr">{said}</span>
  if (mark === 'now')
    return (
      <li className="nui-spine-row nui-spine-now" style={{ minHeight: 26 }}>
        {rail}
        {spoken}
        <span className="nui-spine-line" />
        <span className="nui-t-smallStrong nui-spine-chip" aria-hidden="true">
          {label}
        </span>
        {content}
      </li>
    )
  return (
    <li
      className="nui-spine-row"
      style={{ paddingInlineStart: words + 26, minHeight: Math.max(m + lines / 2, m + 10) }}
    >
      {rail}
      {spoken}
      <span className="nui-spine-words" style={{ width: words, top: m - lines / 2 }} aria-hidden="true">
        {label ? (
          <span className="nui-t-smallStrong" style={{ color: toneOf(item?.tone) ?? undefined }}>
            {label}
          </span>
        ) : null}
        {detail ? <span className="nui-t-small nui-spine-detail">{detail}</span> : null}
      </span>
      <span className="nui-spine-mark" style={{ left: words + 12, top: m }}>
        <SpineMark mark={mark} />
      </span>
      {content}
    </li>
  )
}

function Spine({ p, parent }: NodeProps): ReactNode {
  const inWidget = useContext(InWidgetContext)
  const [el, setEl] = useState<HTMLElement | null>(null)
  const w = useBox(el)[0]
  const raw = p.raw('items')
  const items = (Array.isArray(raw) ? raw : []) as SpineRow[]
  const asked = Math.max(0, p.num('labelWidth') ?? 64)
  const words = w ? Math.min(asked, 0.4 * w) : asked
  const gap = p.num('gap') ?? 12
  const host = useHost()
  const all = p.node.slots.get(0) ?? []
  // What isn't drawn has no row, and leaves no place on the rail.
  const children = all
    .map((id, i) => ({ id, i }))
    .filter(({ id }) => {
      const node = host.tree.nodes.get(id)
      return node && !hidden(node)
    })
  return (
    <ul
      ref={setEl as (el: HTMLUListElement | null) => void}
      {...common(p, parent, inWidget ? 'nui-spine nui-widget-cut' : 'nui-spine', { gap })}
    >
      <ParentContext.Provider value="column">
        {children.map(({ id, i }, k) => (
          <SpineStop
            key={id}
            item={items[i] && typeof items[i] === 'object' ? items[i] : null}
            child={id}
            words={words}
            gap={gap}
            first={k === 0}
            last={k === children.length - 1}
          />
        ))}
      </ParentContext.Provider>
    </ul>
  )
}

const visibleTag = catalog.commonProps.find((c) => c.name === 'visible')?.tag as number
const hidden = (node: { props: Map<number, Json> }): boolean => node.props.get(visibleTag) === false

// ── Tiles ────────────────────────────────────────────────────────────────────

function Tiles({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const inWidget = useContext(InWidgetContext)
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [w, h] = useBox(el)
  const inner = useRef<HTMLDivElement | null>(null)
  const children = p.node.slots.get(0) ?? []
  const ids = p.strs('ids') ?? []
  const layouts = p.raw('layouts') as unknown as LayoutIn[] | null
  const gap = Math.max(0, p.num('gap') ?? 12)
  const [tall, setTall] = useState<Record<string, number>>({})
  // Whether the node has a height that isn't its rows'.
  const bound = p.num('height') !== null || (p.num('weight') ?? 0) > 0 || p.en('alignSelf') === 'stretch' ? h : null
  // Of two children with one id the first counts, and one with none isn't drawn.
  const named = children.flatMap((child, i) => {
    const id = ids[i]
    const node = host.tree.nodes.get(child)
    return id === undefined || ids.indexOf(id) !== i || !node || i >= catalog.limits.maxTiles
      ? []
      : [{ id, child, there: !hidden(node) }]
  })
  const there = new Set(named.filter((n) => n.there).map((n) => n.id))
  const width = w || 320
  const place = (heightOf: (id: string, w: number) => number) =>
    placeTiles(width, { ids, layouts, gap, height: bound, there: (id) => there.has(id) }, heightOf)
  const placed = place((id) => tall[id] ?? 0)
  const at = new Map(placed.tiles.map((t) => [t.id, t]))

  // How tall each is by itself at the width it gets: laid out free for a moment, before anything is painted.
  const measure = useRef(() => {})
  measure.current = () => {
    const box = inner.current
    if (!box) return
    const next: Record<string, number> = {}
    place((id, wide) => {
      const outer = ([...box.children] as HTMLElement[]).find((e) => e.dataset.tile === id)
      const tile = outer?.firstElementChild as HTMLElement | undefined
      if (!outer || !tile) return 0
      const was = [outer.style.display, tile.style.width, tile.style.height]
      outer.style.display = 'block'
      tile.dataset.free = ''
      tile.style.width = `${wide}px`
      tile.style.height = 'auto'
      next[id] = Math.ceil(tile.offsetHeight)
      delete tile.dataset.free
      ;[outer.style.display, tile.style.width, tile.style.height] = was
      return next[id]
    })
    setTall((old) =>
      Object.keys(next).length === Object.keys(old).length && Object.entries(next).every(([k, v]) => old[k] === v)
        ? old
        : next,
    )
  }
  useLayoutEffect(() => measure.current())
  useEffect(() => {
    const box = inner.current
    if (!box || typeof MutationObserver === 'undefined') return
    let frame = 0
    const again = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => measure.current())
    }
    // What the tiles hold changes by itself; where they stand, this node changes.
    const observer = new MutationObserver((all) => {
      if (all.some((m) => !(m.type === 'attributes' && (m.target as Element).closest('.nui-tile-in') === m.target)))
        again()
    })
    observer.observe(box, {
      subtree: true,
      childList: true,
      characterData: true,
      attributes: true,
      attributeFilter: ['class', 'style'],
    })
    box.addEventListener('load', again, true)
    document.fonts?.addEventListener?.('loadingdone', again)
    return () => {
      cancelAnimationFrame(frame)
      observer.disconnect()
      box.removeEventListener('load', again, true)
      document.fonts?.removeEventListener?.('loadingdone', again)
    }
  }, [])

  // parts.moves: another layout, or other ids, and the tiles go to their places; a width alone follows the hand.
  const form = JSON.stringify([layoutAt(layouts, width), layouts, ids])
  const last = useRef(form)
  const [moves, setMoves] = useState(0)
  useLayoutEffect(() => {
    if (last.current === form) return
    last.current = form
    if (!still()) setMoves((n) => n + 1)
  }, [form])
  useEffect(() => {
    if (!moves) return
    const timer = setTimeout(() => setMoves(0), 320)
    return () => clearTimeout(timer)
  }, [moves])

  const attrs = common(p, parent, inWidget ? 'nui-tiles nui-widget-cut' : 'nui-tiles')
  const scrolls = bound !== null && !inWidget && placed.height > bound + 0.5
  return (
    <div ref={setEl} {...attrs} data-scrolls={scrolls || undefined} data-own={bound === null || undefined}>
      <div ref={inner} className="nui-tiles-in" style={{ height: placed.height }} data-moves={moves ? '' : undefined}>
        <ParentContext.Provider value="column">
          {named.map(({ id, child }) => (
            <TileBox key={child} id={id} at={at.get(id)} order={placed.tiles.findIndex((t) => t.id === id)}>
              <NodeView id={child} />
            </TileBox>
          ))}
        </ParentContext.Provider>
      </div>
    </div>
  )
}

function TileBox({
  id,
  at,
  order,
  children,
}: {
  id: string
  at: PlacedTile | undefined
  order: number
  children: ReactNode
}): ReactNode {
  // The order it is read in, with no element moved, which would lose its scroll. A string: React writes a number in px.
  const box: CSSProperties = at
    ? { insetInlineStart: at.x, top: at.y, width: at.w, height: at.h, ...({ readingOrder: `${order}` } as object) }
    : { display: 'none' }
  return (
    <div className="nui-tile" data-tile={id} style={box}>
      <div className="nui-tile-in nui-stretch" style={at ? { width: at.w, height: at.h } : undefined}>
        {children}
      </div>
    </div>
  )
}

export const PARTS_COMPONENTS: Record<string, NodeComponent> = { Ring, Road, Spine, Tiles }
