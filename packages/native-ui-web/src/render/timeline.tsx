/**
 * Timeline (catalogue 5, and catalogue 8's spans): lanes over one axis of time. Each lane has its words beside it (from
 * 560 px, or dense) or over it, its marks, and its spans: a capsule with what is done of it, or a block for each thing in
 * it, the day it is due and the day it lands, who is on it. catalog.json's Timeline, `timeAndData` and `parts` say how;
 * `@iii-dev/native-ui/parts` places the spans. It follows the clock, a minute at a time.
 */

import {
  countsOf,
  laneOf,
  linesOf,
  type PartIn,
  type PlacedSpan,
  placeSpan,
  type SpanIn,
  writtenOf,
} from '@iii-dev/native-ui/parts'
import {
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  useContext,
  useMemo,
  useState,
} from 'react'
import { catalog, type Json } from '../host/catalog'
import {
  common,
  hueColor,
  Icon,
  InWidgetContext,
  ItemContext,
  OverlayContext,
  subscribed,
  toneColor,
  useFire,
  useHost,
} from './core'
import { useBox } from './files'
import { type TextWidth, useTextWidth } from './measure'
import type { NodeComponent, NodeProps } from './node'
import {
  countsInWords,
  Diamond,
  Disc,
  Faces,
  hueOf,
  isTap,
  Lines,
  nearest,
  type PartBlock,
  PartBlockBox,
  Readout,
  Said,
  say,
  stateFill,
  toneOf,
  useClock,
  useReadout,
  whoOf,
} from './parts'
import { PinDisc } from './pieces'
import { DAY, monthsOf, stepOf, stretchAt, ticksOf, zoneOf } from './time-axis'
import { useHostState } from './view-state'

interface Mark {
  at: number
  for?: number
  id?: string
  state?: string
}
interface Span extends Omit<SpanIn, 'items'> {
  items?: PartBlock[]
  label?: string
  detail?: string
  note?: string
  noteTone?: string
  who?: Json
  a11y?: string
}
interface Track {
  id: string
  label: string
  detail?: string
  detailTone?: string
  detailIcon?: string
  hue?: string
  marks?: Mark[]
  band?: { every: number; from?: number; to?: number }
  note?: string
  muted?: boolean
  spans?: Span[]
  n?: number
  end?: string
  parts?: PartIn[]
  total?: number
  lead?: string
  asks?: number
}
interface Highlight {
  at: number
  for: number
  tone?: string
  label?: string
}

const WIDE = 560
const isNumber = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
const objects = <T,>(v: unknown): T[] => (Array.isArray(v) ? v : []).filter((e) => e && typeof e === 'object') as T[]

/** The tracks drawn, at most as many, with as many marks and spans, as the limits say; the first of two with one id. */
function tracksOf(raw: Json): { tracks: Track[]; more: number } {
  const { maxTimelineTracks, maxTimelineMarks, maxTimelineSpans, maxBlocks } = catalog.limits
  const seen = new Set<string>()
  const all = objects<Track>(raw).filter(
    (t) => typeof t.id === 'string' && typeof t.label === 'string' && !seen.has(t.id) && seen.add(t.id),
  )
  let marks = maxTimelineMarks
  let spans = maxTimelineSpans
  let left = 0
  const tracks = all.slice(0, maxTimelineTracks).map((t) => {
    const own = objects<Mark>(t.marks).filter((m) => isNumber(m.at))
    const shown = own.slice(0, marks)
    marks -= shown.length
    left += own.length - shown.length
    if (!Array.isArray(t.spans)) return { ...t, marks: shown }
    const ids = new Set(shown.map((m) => m.id))
    const work = objects<Span>(t.spans).filter((s) => typeof s.id === 'string' && !ids.has(s.id) && ids.add(s.id))
    const taken = work.slice(0, spans)
    spans -= taken.length
    left += work.length - taken.length
    return {
      ...t,
      marks: shown,
      spans: taken.map((s) => {
        if (!s.items) return s
        const items = objects<PartBlock>(s.items).slice(0, Math.min(maxBlocks, marks))
        marks -= items.length
        return { ...s, items }
      }),
    }
  })
  return { tracks, more: all.length - tracks.length || left }
}

/** The light or the dark ink, whichever reads better over `color`, a colour of tokens.css (parts.words). */
function inkOver(color: string, root: HTMLElement | null): string {
  const name = /var\((--[\w-]+)\)/.exec(color)?.[1]
  const hex = name && root ? getComputedStyle(root).getPropertyValue(name).trim() : ''
  if (!/^#[0-9a-f]{6}$/i.test(hex)) return '#0a0a0a'
  const [r, g, b] = [1, 3, 5].map((i) => {
    const v = Number.parseInt(hex.slice(i, i + 2), 16) / 255
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
  })
  const light = 0.2126 * r + 0.7152 * g + 0.0722 * b
  return 1.05 / (light + 0.05) > (light + 0.05) / 0.053 ? '#fafafa' : '#0a0a0a'
}

/** What every lane needs to know of the axis and of the node. */
interface Frame {
  from: number
  to: number
  real: boolean
  zone: string | undefined
  locale: string
  now: number
  line: boolean
  /** The width of the lanes. */
  w: number
  form: 'wide' | 'narrow' | 'dense'
  ticks: number[]
  highlights: Highlight[]
  measure: TextWidth
  root: HTMLElement | null
}

const words = (t: Track, dense: boolean): number => {
  const name = dense ? 16 : t.n ? 22 : 20
  if (dense) return name
  const under = t.detail || t.lead || (t.asks ?? 0) > 0
  return name + (t.parts ? 12 : 0) + (under ? 16 + (t.parts ? 6 : 0) : 0)
}
/** Whether a track says more than a name and a detail: over its lane it then has all of it. */
const rich = (t: Track): boolean => !!(t.lead || t.end || t.parts || (t.asks ?? 0) > 0)

interface PlacedLane {
  /** The words over a narrow lane. */
  over: number
  /** All of it. */
  height: number
  /** The capsules' height, and the middle of each line, from the lane's top. */
  h: number
  middles: number[]
  /** The lane with one line. */
  one: number
  at: (number | null)[]
}
function placeLane(t: Track, f: Pick<Frame, 'form' | 'zone'>, named: boolean): PlacedLane {
  const dense = f.form === 'dense'
  const tall = named ? words(t, dense) : 0
  const over = f.form === 'narrow' && named ? 8 + (rich(t) ? tall : t.n ? 22 : 20) + 4 : 0
  const lines = t.spans ? linesOf(t.spans, f.zone, catalog.limits.maxTimelineLines) : { lines: 1, at: [] }
  const lane = laneOf(lines.lines, f.form, { words: f.form === 'wide' ? tall : 0, small: 16 })
  if (!t.spans && !rich(t)) {
    const height = dense ? 24 : f.form === 'wide' ? Math.max(56, tall + 8) : 28
    return { over, height: over + height, h: lane.h, middles: [over + height / 2], one: height, at: [] }
  }
  return {
    ...{ over, height: over + lane.height, h: lane.h, at: lines.at, one: lane.one },
    middles: lane.middles.map((m) => over + m),
  }
}

const dates = new Map<string, Intl.DateTimeFormat>()
function written(at: number, locale: string, zone: string | undefined, options: Intl.DateTimeFormatOptions): string {
  const key = JSON.stringify([locale, zone, options])
  let f = dates.get(key)
  if (!f) {
    try {
      f = new Intl.DateTimeFormat(locale, { ...options, timeZone: zone })
    } catch {
      f = new Intl.DateTimeFormat('en-US', { ...options, timeZone: zone })
    }
    dates.set(key, f)
  }
  return f.format(at)
}
const TIME = { hour: 'numeric', minute: '2-digit' } as const
const DATE = { month: 'short', day: 'numeric' } as const

function Timeline({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const fire = useFire()
  const measure = useTextWidth()
  const root = useContext(OverlayContext)
  const inRow = useContext(ItemContext) !== null
  const inWidget = useContext(InWidgetContext)
  const { env } = useHostState(host)
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [lanesEl, setLanes] = useState<HTMLElement | null>(null)
  const width = useBox(el)[0] || 320
  const room = useBox(lanesEl)[1]
  const now = useClock(true)
  const [focus, setFocus] = useState<{ lane: number; at: number } | null>(null)

  const raw = p.raw('tracks')
  const { tracks, more } = useMemo(() => tracksOf(raw), [raw])
  const given = { from: p.num('from'), to: p.num('to') }
  const real = given.from !== null && given.to !== null && given.to > given.from
  const { from, to } = real ? (given as { from: number; to: number }) : { from: 0, to: 1 }
  const dense = p.bool('dense')
  const form = dense ? 'dense' : width >= WIDE ? 'wide' : 'narrow'
  const asked = p.num('labelWidth')
  const named = asked === null || asked > 0
  const column = form === 'narrow' ? 0 : Math.min(asked ?? (dense ? 84 : 220), width * 0.4)
  const w = Math.max(0, width - column)
  const zone = zoneOf(p.str('zone') ?? env.timeZone)
  const step = real ? stepOf(to - from, w) : null
  // biome-ignore lint/correctness/useExhaustiveDependencies: `step` is a new object each time; its two numbers say it
  const ticks = useMemo(() => (step ? ticksOf(from, to, zone, step) : []), [from, to, zone, step?.days, step?.minutes])
  const highlights = objects<Highlight>(p.raw('highlights'))
    .filter((l) => isNumber(l.at) && isNumber(l.for))
    .slice(0, catalog.limits.maxTimelineHighlights)
  const inside = real && now >= from && now <= to
  const line = p.bool('now') && inside
  const frame: Frame = {
    ...{ from, to, real, zone, now, line, w, form, ticks, highlights, measure, root },
    locale: env.locale,
  }
  const lanes = tracks.map((t) => placeLane(t, frame, named))
  const own = lanes.reduce((sum, l) => sum + l.height, 0)
  // What a height larger than its own gives each lane, half of it above.
  const spare = lanes.length ? Math.max(0, room - own) / lanes.length : 0

  const live = subscribed(p, 'select') && !inRow
  const selected = p.str('selected')
  const send = (t: Track, it: Hit | null) => {
    if (!t.spans) return fire(p.node, 'select', [t.id, it?.id ?? null])
    fire(p.node, 'select', [t.id, it?.id ?? null, it?.item ?? null])
  }
  const stops = (t: Track): Hit[] => {
    const spans = [...(t.spans ?? [])].sort((a, b) => (a.from ?? 0) - (b.from ?? 0))
    return spans.length
      ? spans.flatMap((s): Hit[] => {
          const some = (s.items ?? []).flatMap((b) => (b.id ? [{ id: s.id, item: b.id }] : []))
          return some.length ? some : [{ id: s.id }]
        })
      : (t.marks ?? []).flatMap((m) => (m.id ? [{ id: m.id }] : []))
  }
  const onKeyDown = (e: KeyboardEvent) => {
    if (!focus || !tracks.length) return
    const { lane, at } = focus
    const step = { ArrowDown: [1, 0], ArrowUp: [-1, 0], ArrowRight: [0, 1], ArrowLeft: [0, -1] }[e.key]
    if (isTap(e)) send(tracks[lane], stops(tracks[lane])[at] ?? null)
    else if (step?.[0]) setFocus({ lane: Math.min(tracks.length - 1, Math.max(0, lane + step[0])), at: -1 })
    else if (step) setFocus({ lane, at: Math.min(stops(tracks[lane]).length - 1, Math.max(-1, at + step[1])) })
    else return
    e.preventDefault()
    e.stopPropagation()
  }

  const attrs = common(p, parent, 'nui-timeline')
  const lightsSaid = highlights.flatMap((l) =>
    l.label ? [`${l.label}, ${written(l.at, env.locale, zone, DATE)}`] : [],
  )
  return (
    // biome-ignore lint/a11y/useSemanticElements: a group of lanes, not of a form's fields
    <div
      ref={setEl}
      {...attrs}
      role="group"
      tabIndex={live && tracks.length ? 0 : undefined}
      onKeyDown={live ? onKeyDown : undefined}
      onFocus={
        live
          ? (e) =>
              e.target === e.currentTarget &&
              setFocus({
                lane: Math.max(
                  0,
                  tracks.findIndex((t) => t.id === selected),
                ),
                at: -1,
              })
          : undefined
      }
      onBlur={live ? () => setFocus(null) : undefined}
    >
      {lightsSaid.length ? <span className="nui-sr">{lightsSaid.join('. ')}</span> : null}
      {real && !dense ? (
        <Axis frame={frame} column={column} months={p.bool('months')} step={step} nowLabel={p.str('nowLabel')} />
      ) : null}
      <div ref={setLanes} className="nui-tl-lanes" data-cut={inWidget || undefined}>
        <Links tracks={tracks} lanes={lanes} frame={frame} column={column} spare={spare} />
        {tracks.map((t, i) => (
          <Lane
            key={t.id}
            track={t}
            lane={lanes[i]}
            frame={frame}
            column={column}
            named={named}
            lead={Math.max(0, ...tracks.map((o) => (o.lead ? measure(o.lead, 'small') : 0)))}
            last={i === tracks.length - 1}
            selected={selected === t.id}
            focus={focus?.lane === i ? (stops(t)[focus.at] ?? 'lane') : null}
            onPick={live ? (it) => send(t, it) : undefined}
          />
        ))}
      </div>
      {more > 0 ? <div className="nui-t-small nui-tl-more">{more} more</div> : null}
    </div>
  )
}

// ── The axis ─────────────────────────────────────────────────────────────────

function Axis({
  frame: f,
  column,
  months,
  step,
  nowLabel,
}: {
  frame: Frame
  column: number
  months: boolean
  step: { days: number } | null
  nowLabel: string | null
}): ReactNode {
  const x = (t: number) => ((t - f.from) / (f.to - f.from)) * f.w
  const days = !!step?.days
  const chip = f.line ? (nowLabel ?? written(f.now, f.locale, f.zone, TIME)) : null
  const chipWide = chip ? Math.min(f.measure(chip, 'codeSmall') + 13, f.w) : 0
  // Over the column of labels when there is one; never out of the node.
  const chipLeft = Math.min(f.w - chipWide, Math.max(-column, x(f.now) - chipWide / 2))
  let end = Number.NEGATIVE_INFINITY
  const labels = f.ticks.flatMap((t) => {
    const text = !days
      ? written(t, f.locale, f.zone, TIME)
      : months
        ? written(t, f.locale, f.zone, { day: 'numeric' })
        : written(t, f.locale, f.zone, (step?.days ?? 0) < 7 ? { weekday: 'short', day: 'numeric' } : DATE)
    const wide = f.measure(text, 'codeSmall')
    const left = x(t) - wide / 2
    const touches = chip !== null && left + wide > chipLeft - 6 && left < chipLeft + chipWide + 6
    if (left < -column || left + wide > f.w || left < end + 6 || touches) return []
    end = left + wide
    return [{ t, text, left }]
  })
  const starts = months && days ? monthsOf(f.from, f.to, f.zone) : []
  const names = starts.flatMap((t, i) => {
    const text = written(t, f.locale, f.zone, { month: 'long' })
    const next = i + 1 < starts.length ? x(starts[i + 1]) - 8 : f.w
    return x(t) + f.measure(text, 'smallStrong') > next ? [] : [{ t, text }]
  })
  return (
    <div className="nui-tl-axis" style={{ height: months ? 44 : 24, marginLeft: column }} aria-hidden="true">
      {names.map(({ t, text }) => (
        <span key={t} className="nui-t-smallStrong nui-tl-month" style={{ left: x(t) }}>
          {text}
        </span>
      ))}
      {labels.map(({ t, text, left }) => (
        <span key={t} className="nui-t-codeSmall nui-tl-tick" style={{ left }}>
          {text}
        </span>
      ))}
      {chip ? (
        <>
          <span className="nui-tl-stem" style={{ left: x(f.now) - 1 }} />
          <span className="nui-t-codeSmall nui-tl-chip" style={{ left: chipLeft, width: chipWide }}>
            {chip}
          </span>
        </>
      ) : null}
    </div>
  )
}

// ── A lane ───────────────────────────────────────────────────────────────────

interface Hit {
  id: string
  item?: string
}
/** What a finger can take in a lane, where it was drawn: a block before its span, a span before a mark. */
interface Target {
  /** null: a mark with no id, of which select says the track alone. */
  it: Hit | null
  rank: number
  box: [x: number, y: number, w: number, h: number]
  /** What the readout says of it. */
  text: string
}

const sameHit = (a: Hit | null, b: Hit | null) => a?.id === b?.id && a?.item === b?.item

function Lane({
  track: t,
  lane,
  frame: f,
  column,
  named,
  lead,
  last,
  selected,
  focus,
  onPick,
}: {
  track: Track
  lane: PlacedLane
  frame: Frame
  column: number
  named: boolean
  lead: number
  last: boolean
  selected: boolean
  focus: Hit | 'lane' | null
  onPick?: (it: Hit | null) => void
}): ReactNode {
  const dense = f.form === 'dense'
  const spans = Array.isArray(t.spans)
  const color = t.muted ? 'var(--nui-muted)' : spans ? hueOf(t.hue) : (hueColor(t.hue) ?? 'var(--nui-text)')
  const targets: Target[] = []
  const marks = f.real ? drawMarks(t, lane, f, color, targets) : null
  const work = f.real && spans ? drawSpans(t, lane, f, color, targets) : null
  const under = (e: MouseEvent | PointerEvent): Target | null => {
    const strip = (e.currentTarget as HTMLElement).getBoundingClientRect()
    const x = e.clientX - strip.left - column
    // The lines stand in the middle of a lane that was given more height.
    const y = e.clientY - strip.top - Math.max(0, strip.height - lane.height) / 2
    if (x < -24) return null
    const hit = targets.filter(({ box }) => x >= box[0] && x <= box[0] + box[2] && y >= box[1] && y <= box[1] + box[3])
    if (hit.length) return hit.reduce((a, b) => (b.rank < a.rank ? b : a))
    return nearest(
      targets.map((target) => ({ it: target, box: target.box })),
      x,
      y,
    )
  }
  const { held, handlers } = useReadout((e) => under(e)?.text ?? null)
  const isRich = rich(t)
  const texts =
    named || f.form === 'narrow' ? (
      <div
        className="nui-tl-words"
        style={
          f.form === 'narrow'
            ? { left: 0, right: 0, top: 8 }
            : { left: 0, width: column, top: lane.middles[0] - words(t, dense) / 2 }
        }
      >
        {named ? <Words track={t} color={color} form={f.form} rich={isRich} lead={lead} /> : null}
      </div>
    ) : null
  const note =
    t.note &&
    f.real &&
    !t.band &&
    !(t.marks ?? []).some((m) => m.at + (m.for ?? 0) >= f.from && m.at < f.to) &&
    !t.spans?.length
      ? t.note
      : null
  const x = (at: number) => ((at - f.from) / (f.to - f.from)) * f.w
  const noteWide = note ? f.measure(note, 'small') + 9 : 0
  // It never lies under the line of now: it moves to the side of it with room.
  const noteLeft = !f.line || f.w - noteWide >= x(f.now) + 1 ? f.w - noteWide : x(f.now) - 1 - noteWide
  const past = (t.marks ?? []).filter((m) => m.at <= f.now).length
  const failed = (t.marks ?? []).filter((m) => m.state === 'failed').length
  const spoken = say(
    t.label,
    t.end,
    t.lead,
    t.detail,
    (t.asks ?? 0) > 0 && `${t.asks} ${t.asks === 1 ? 'waits' : 'wait'} for you`,
    !!t.marks?.length && `${past} past, ${t.marks.length - past} to come`,
    failed > 0 && `${failed} failed`,
    note,
  )
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the buttons for the keyboard and a screen reader are inside
    // biome-ignore lint/a11y/useKeyWithClickEvents: the Timeline hears the keys
    <div
      className="nui-tl-lane"
      style={{ flexBasis: lane.height, minHeight: lane.height }}
      data-track={t.id}
      data-selected={selected || undefined}
      data-last={last || undefined}
      data-focus={focus === 'lane' || undefined}
      data-select={onPick ? '' : undefined}
      onClick={
        onPick
          ? (e) => {
              e.stopPropagation()
              onPick(under(e)?.it ?? null)
            }
          : undefined
      }
      {...handlers}
    >
      {f.real ? (
        <div className="nui-tl-back" style={{ left: column, top: lane.over }}>
          {f.highlights.map((l, i) => {
            const at = stretchAt([l.at, l.at + Math.max(0, l.for)], f, f.w, 12, true)
            const tone = toneOf(l.tone) ?? 'var(--nui-muted)'
            return at ? (
              // biome-ignore lint/suspicious/noArrayIndexKey: highlights are positional
              <span key={i} className="nui-tl-light" style={{ left: at[0], width: at[1], color: tone }} />
            ) : null
          })}
          {f.ticks.map((at) => (
            <span key={at} className="nui-tl-hair" style={{ left: Math.round(x(at) - 0.5) }} />
          ))}
        </div>
      ) : null}
      {f.line ? <span className="nui-tl-now" style={{ left: column + x(f.now) - 1, top: lane.over }} /> : null}
      <div className="nui-tl-in" style={{ height: lane.height }}>
        {texts}
        <div className="nui-tl-strip" style={{ left: column, width: f.w }}>
          {marks}
          {work}
          {note && noteLeft >= 0 ? (
            <span className="nui-t-small nui-tl-note" style={{ left: noteLeft, top: lane.middles[0] - 8 }}>
              {note}
            </span>
          ) : null}
          {focus && focus !== 'lane'
            ? targets
                .filter((g) => sameHit(g.it, focus))
                .slice(0, 1)
                .map(({ box }) => (
                  <span
                    key="focus"
                    className="nui-tl-focus"
                    style={{ left: box[0] - 4, top: box[1] - 4, width: box[2] + 8, height: box[3] + 8 }}
                  />
                ))
            : null}
        </div>
      </div>
      <Said text={spoken} selected={selected} onPick={onPick ? () => onPick(null) : undefined} />
      {targets
        .filter((g, i) => !g.it || targets.findIndex((o) => sameHit(o.it, g.it)) === i)
        .map((g, i) => (
          <Said
            key={g.it ? `${g.it.id} ${g.it.item ?? ''}` : `at ${i}`}
            text={g.text}
            onPick={onPick && g.it ? () => onPick(g.it) : undefined}
          />
        ))}
      <Readout held={held} width={column + f.w} />
    </div>
  )
}

/** The words of a track: its dot or its number, its name, how far it is, how it goes and who waits. */
function Words({
  track: t,
  color,
  form,
  rich,
  lead,
}: {
  track: Track
  color: string
  form: Frame['form']
  rich: boolean
  lead: number
}): ReactNode {
  const dense = form === 'dense'
  const quiet = t.muted ? 'var(--nui-muted)' : undefined
  const tone = toneOf(t.detailTone) ?? 'var(--nui-muted)'
  const number = Number.isInteger(t.n) && (t.n as number) >= 1 && (t.n as number) <= 999
  const dot = number ? (
    <span className="nui-tl-pin">
      <PinDisc n={t.n} hue={t.muted ? 'none' : t.hue} on="page" size={dense ? 18 : 22} ink={color} />
    </span>
  ) : (
    <span className="nui-dot8" style={{ background: color, marginInlineEnd: 8 }} />
  )
  const name = (
    <span className={`${dense ? 'nui-t-small' : 'nui-t-strong'} nui-tl-name`} style={{ color: quiet }}>
      {t.label}
    </span>
  )
  if (form === 'narrow' && !rich)
    return (
      <div className="nui-tl-line">
        {dot}
        {name}
        {t.detail ? (
          <span className="nui-t-small nui-tl-beside" style={{ color: tone }}>
            {t.detail}
          </span>
        ) : null}
      </div>
    )
  const asks = (t.asks ?? 0) > 0
  return (
    <>
      <div className="nui-tl-line">
        {dot}
        {name}
        {t.end && !dense ? <span className="nui-t-strong nui-tl-end">{t.end}</span> : null}
      </div>
      {t.parts && !dense ? <Bar parts={t.parts} total={t.total} color={color} /> : null}
      {!dense && (t.detail || t.lead || asks) ? (
        <div
          className="nui-tl-line nui-t-small"
          style={t.parts ? { marginTop: 6 } : { paddingInlineStart: number ? 34 : 16 }}
        >
          {t.lead ? (
            <span className="nui-tl-lead" style={{ width: Math.ceil(lead) }}>
              {t.lead}
            </span>
          ) : null}
          {t.detail && t.detailIcon ? (
            <span className="nui-tl-icon">
              <Icon name={t.detailIcon} size={14} color={tone} />
            </span>
          ) : null}
          <span className="nui-tl-detail" style={{ color: tone }}>
            {t.detail}
          </span>
          {asks ? (
            <span className="nui-t-smallStrong nui-tl-asks">
              <Icon name="hand" size={14} />
              {t.asks}
            </span>
          ) : null}
        </div>
      ) : null}
    </>
  )
}

/** How far a track is, as a Meter with states. */
function Bar({ parts, total, color }: { parts: PartIn[]; total?: number; color: string }): ReactNode {
  const counts = countsOf(parts, total)
  return (
    <div className="nui-tl-bar">
      {(['done', 'review', 'doing', 'todo'] as const)
        .filter((s) => counts[s] > 0 || (s === 'todo' && !counts.total))
        .map((s) => (
          <span key={s} data-state={s} style={{ flex: `${counts[s] || 1} 1 0`, background: stateFill(s, color) }}>
            {s === 'doing' ? <Lines color={color} /> : null}
          </span>
        ))}
    </div>
  )
}

// ── Marks ────────────────────────────────────────────────────────────────────

function drawMarks(t: Track, lane: PlacedLane, f: Frame, color: string, targets: Target[]): ReactNode {
  const height = lane.one
  const middle = lane.middles[0]
  const x = (at: number) => ((Math.min(f.to, Math.max(f.from, at)) - f.from) / (f.to - f.from)) * f.w
  const band = t.band && isNumber(t.band.every) && t.band.every > 0 ? t.band : null
  const [a, b] = band ? [x(band.from ?? f.from), x(band.to ?? f.to)] : [0, 0]
  const edge = Math.min(b, Math.max(a, x(f.now)))
  return (
    <>
      {band && edge > a ? (
        <span
          className="nui-tl-band"
          style={{ left: a, width: edge - a, top: middle - 0.35 * height, height: 0.7 * height, color }}
        />
      ) : null}
      {band && b > edge ? (
        <span className="nui-tl-band" style={{ left: edge, width: b - edge, top: middle - 1, height: 2, color }} />
      ) : null}
      {(t.marks ?? []).map((m, i) => {
        const running = m.state === 'running'
        const until = running ? Math.max(m.at, f.now) : m.at + Math.max(0, m.for ?? 0)
        const at = stretchAt([m.at, until], f, f.w, f.form === 'dense' ? 3 : 4)
        if (!at) return null
        const failed = m.state === 'failed'
        const missed = m.state === 'missed'
        const solid = !missed && (running || m.at <= f.now)
        const tall = failed ? height : height * 0.7
        const ink = missed ? 'var(--nui-muted)' : failed && !t.muted && solid ? 'var(--nui-destructive-text)' : color
        const when = written(m.at, f.locale, f.zone, f.to - f.from > DAY ? { ...DATE, ...TIME } : TIME)
        const text = say(t.label, when, m.state && m.state !== 'ok' && m.state)
        if (m.id !== undefined || !t.spans)
          targets.push({
            it: m.id === undefined ? null : { id: m.id },
            ...{ rank: 2, box: [at[0], middle - tall / 2, at[1], tall], text },
          })
        return (
          <span
            // biome-ignore lint/suspicious/noArrayIndexKey: marks are positional
            key={i}
            className="nui-tl-mark"
            data-look={solid ? 'solid' : 'hollow'}
            data-state={m.state}
            style={{
              ...{ left: at[0], width: at[1], top: middle - tall / 2, height: tall },
              ...(solid ? { background: ink } : { border: `${at[1] < 4 ? 1 : 1.5}px solid ${ink}` }),
            }}
          />
        )
      })}
    </>
  )
}

// ── Spans ────────────────────────────────────────────────────────────────────

/** Where a span stands on the lanes' width, `h` tall. */
const placeIn = (s: Span, f: Frame, h: number) =>
  placeSpan(s as SpanIn, {
    ...{ from: f.from, to: f.to, w: f.w, h, now: f.now, zone: f.zone ?? null },
    dense: f.form === 'dense',
  })
const LINE = 16
const SMALL_FACE = 16
const goalOf = (s: Span) => s.to ?? s.due ?? s.lands

/** The words on a capsule: where they begin, the label as wide as it is drawn, the detail when it fits. */
interface Label {
  x: number
  label: string
  labelWide: number
  detail: string
}

function drawSpans(t: Track, lane: PlacedLane, f: Frame, color: string, targets: Target[]): ReactNode {
  const spans = t.spans ?? []
  const x = (at: number) => ((at - f.from) / (f.to - f.from)) * f.w
  const laid = spans.map((s) => laySpan(s, f, lane.h))
  const written = writtenOf(
    spans as SpanIn[],
    lane.at,
    laid.map((l) => l?.words ?? null),
  )
  return spans.map((s, i) => {
    const line = lane.at[i]
    const it = laid[i]
    if (!it) return null
    if (line === null || line === undefined) return null
    // Where the next thing on this line begins: a note ends before it.
    const until = Math.min(
      f.w,
      ...spans.flatMap((o, k) =>
        k !== i && lane.at[k] === line && isNumber(o.from) && o.from >= (s.from ?? 0) ? [x(o.from) - 8] : [],
      ),
    )
    const own = written[i] ? it : { ...it, label: null }
    return (
      <span key={s.id}>{drawSpan(s, t, f, own, { color, middle: lane.middles[line], h: lane.h, until }, targets)}</span>
    )
  })
}

/** Where the faces of a capsule stand, how many of them, and where they end; null for none. */
function placeFaces(
  who: number,
  f: Frame,
  size: number,
  [left, right]: [number, number],
  now: number,
): { x: number; shown: number; end: number } | null {
  for (let shown = Math.min(3, who); shown > 0; shown--) {
    const more = who - shown
    const wide = size * (1 + ((shown - 1) * 2) / 3) + (more ? 4 + f.measure(`+${more}`, 'micro') : 0)
    const last = right - 1 - wide
    const x = now >= right ? last : now <= left ? left + 1 : Math.min(now + 5, last)
    if (x >= left + 1 - 0.01 && x <= last + 0.01) return { x, shown, end: x + wide }
  }
  return null
}

/** Where the words of a capsule stand: clear of the line of now and of the faces (parts.words). */
function placeLabel(
  s: Span,
  f: Frame,
  [left, right]: [number, number],
  faces: { x: number; end: number } | null,
): Label | null {
  const label = s.label ?? ''
  if (!label) return null
  const wide = f.measure(label, 'smallStrong')
  const under = s.detail ? 6 + f.measure(s.detail, 'small') : 0
  let x = left + 12
  let end = right - 12
  const now = f.line ? ((f.now - f.from) / (f.to - f.from)) * f.w : null
  const things = [
    ...(now !== null && now > left && now < right ? [{ from: now - 1, after: now + 12 }] : []),
    ...(faces ? [{ from: faces.x, after: faces.end + 6 }] : []),
  ].sort((a, b) => a.from - b.from)
  for (const thing of things) {
    const long = x + wide + under <= end ? wide + under : Math.min(wide, end - x)
    if (x + long <= thing.from || x >= thing.after) continue
    if (thing.after + wide <= right - 12) x = thing.after
    else {
      end = Math.min(end, thing.from - 6)
      break
    }
  }
  const room = end - x
  if (room < Math.min(40, wide)) return null
  return { x, label, labelWide: Math.min(wide, room), detail: under && wide + under <= room ? (s.detail ?? '') : '' }
}

/** A span before it is drawn: where it is, its faces, and its words, which another on its line can take from it. */
interface Laid {
  placed: PlacedSpan
  faces: { x: number; shown: number; end: number } | null
  label: Label | null
  /** From where to where its words are, label and detail. */
  words: [from: number, to: number] | null
}

function laySpan(s: Span, f: Frame, h: number): Laid | null {
  const dense = f.form === 'dense'
  const placed = placeIn(s, f, h)
  if (!placed) return null
  const who = whoOf(s.who).length
  const size = dense ? SMALL_FACE : 24
  if (placed.open) {
    const [from, to] = placed.open
    const shown = Math.min(3, who)
    const more = who - shown
    const wide = shown ? size * (1 + ((shown - 1) * 2) / 3) + (more ? 4 + f.measure(`+${more}`, 'micro') : 0) : 0
    const faces = shown ? { x: from + 5, shown, end: from + 5 + wide } : null
    const x = (faces?.end ?? from) + 6
    const labelWide = !dense && s.label ? Math.min(f.measure(s.label, 'smallStrong'), Math.max(0, to - x)) : 0
    const label = labelWide ? { x, label: s.label ?? '', labelWide, detail: '' } : null
    return { placed, faces, label, words: label && [x, x + labelWide] }
  }
  const { box, blocks } = placed
  if (blocks || !box) return { placed, faces: null, label: null, words: null }
  const ends: [number, number] = [box[0], box[0] + box[1]]
  const now = ((f.now - f.from) / (f.to - f.from)) * f.w
  const faces = who ? placeFaces(who, f, size, ends, now) : null
  const label = dense ? null : placeLabel(s, f, ends, faces)
  return { placed, faces, label, words: label && [label.x, label.x + wideOf(label, f)] }
}

/** How wide the words of a capsule are: the label, and the detail 6 dp after it. */
const wideOf = (l: Label, f: Frame) => l.labelWide + (l.detail ? 6 + f.measure(l.detail, 'small') : 0)

/** What a screen reader and the readout say of a span. */
function spanSaid(s: Span, f: Frame): string {
  if (s.a11y) return s.a11y
  const day = (at: number) => written(at, f.locale, f.zone, DATE)
  const until = goalOf(s)
  const parts = s.items?.length ? s.items.map((b) => ({ state: b.state, value: 1 })) : s.parts
  return say(
    s.label,
    s.detail,
    parts && countsInWords(parts as unknown as Json, s.items?.length ? null : s.total),
    isNumber(s.from) && isNumber(until) && !s.open && `from ${day(s.from)} to ${day(until)}`,
    isNumber(s.due) && `due ${day(s.due)}`,
    isNumber(s.lands) && `lands ${day(s.lands)}`,
    ...whoOf(s.who).map((w) => w.name),
    s.note,
  )
}

/**
 * One span: its capsule with what is done of it, or its blocks; the way to the day it lands; its words, faces, days and
 * note. What a finger can take of it goes to `targets`.
 */
function drawSpan(
  s: Span,
  t: Track,
  f: Frame,
  { placed, faces, label }: Laid,
  { color, middle, h, until }: { color: string; middle: number; h: number; until: number },
  targets: Target[],
): ReactNode {
  const dense = f.form === 'dense'
  const top = middle - h / 2
  const spoken = spanSaid(s, f)
  const take = (it: Hit, rank: number, box: Target['box'], text = spoken) => targets.push({ it, rank, box, text })
  const who = whoOf(s.who)
  const size = dense ? SMALL_FACE : 24
  const put = (left: number, wide: number, tall: number) => ({
    left,
    width: wide,
    top: middle - tall / 2,
    height: tall,
  })

  if (placed.open) {
    const [from, to] = placed.open
    const at = label ? label.x + label.labelWide : faces?.end
    const line = at === undefined ? from : at + 8
    take({ id: s.id }, 1, [from, middle - h / 2, to - from, h])
    return (
      <>
        {line < to ? <span className="nui-tl-open" style={{ ...put(line, to - line, 2), color }} /> : null}
        {faces ? (
          <span className="nui-tl-faces" style={put(faces.x, faces.end - faces.x, size)}>
            <Faces who={who} size={size} />
          </span>
        ) : null}
        {label ? (
          <span className="nui-t-smallStrong nui-tl-text" style={{ ...put(label.x, Math.max(0, to - label.x), LINE) }}>
            {label.label}
          </span>
        ) : null}
      </>
    )
  }

  const { box, whole, blocks, due, lands, way } = placed
  const [start] = whole ?? [0]
  const items = (s.items ?? []).slice(0, catalog.limits.maxBlocks)
  const done = placed.parts.find((part) => part.state === 'done')
  const turn = done && box ? Math.min(box[0] + box[1], start + done.x + done.w) : (box?.[0] ?? 0)
  const asks = !blocks && items.some((b) => b.ask)
  const tone = toneColor('attention')
  if (box) take({ id: s.id }, 1, [box[0], top, box[1], h])
  if (way) take({ id: s.id }, 1, [way[0], top, Math.min(f.w, way[0] + way[1]) - way[0] + (blocks ? 5 : 0), h])
  if (due !== null) take({ id: s.id }, 1, [due - 6, middle - 6, 12, 12])
  const note = !dense && s.note ? s.note : null
  const noteWide = note ? f.measure(note, 'micro') : 0
  const noteAt = placed.end + 8
  const noted = note !== null && noteAt + noteWide <= until
  if (noted) take({ id: s.id }, 1, [noteAt, middle - 7, noteWide, 14])

  const wordsAt = (clip: [number, number], ink?: string): ReactNode =>
    label && clip[1] > clip[0] ? (
      <span className="nui-tl-clip" style={{ ...put(clip[0], clip[1] - clip[0], h) }} aria-hidden="true">
        <span
          className="nui-t-smallStrong nui-tl-text"
          style={{ left: label.x - clip[0], width: label.labelWide + 1, top: (h - LINE) / 2, color: ink }}
        >
          {label.label}
        </span>
        {label.detail ? (
          <span
            className="nui-t-small nui-tl-text"
            style={{
              ...{ left: label.x + label.labelWide + 6 - clip[0], top: (h - LINE) / 2 },
              ...(ink ? { color: ink, opacity: 0.8 } : { color: 'var(--nui-muted)' }),
            }}
          >
            {label.detail}
          </span>
        ) : null}
      </span>
    ) : null
  // A line's end left over or under the words would be a speck: on a low capsule all of its height is clear.
  const over = (h - LINE) / 2 - 4
  const clear = over < 3 ? { top: 0, height: h } : { top: over, height: LINE + 8 }
  const wordsWide = label ? wideOf(label, f) : 0

  const capsule =
    !blocks && box ? (
      <span
        className="nui-tl-capsule"
        data-span={s.id}
        data-line={asks ? 'ask' : undefined}
        style={{
          ...put(box[0], box[1], h),
          background: stateFill('todo', color, true),
          borderRadius: [placed.cut[0], placed.cut[1], placed.cut[1], placed.cut[0]]
            .map((cut) => `${cut ? 0 : placed.radius}px`)
            .join(' '),
        }}
      >
        {placed.parts.map((part) => (
          <span
            key={part.state}
            className="nui-tl-part nui-glides"
            data-state={part.state}
            style={{
              ...{ left: start + part.x - box[0], width: part.w },
              background: stateFill(part.state, color, true),
            }}
          >
            {part.state === 'doing' ? (
              <>
                <Lines color={color} />
                {label ? (
                  <span
                    className="nui-tl-clear"
                    style={{
                      ...{ left: label.x - 4 - start - part.x, width: wordsWide + 8, ...clear },
                      background: stateFill('doing', color),
                    }}
                  />
                ) : null}
              </>
            ) : null}
          </span>
        ))}
      </span>
    ) : null

  const blockBoxes = blocks?.map(([x, w], i) => {
    const b = items[i]
    const at = Math.max(0, x)
    const wide = Math.min(f.w, x + w) - at
    if (wide <= 0) return null
    if (b.id) {
      const words = say(
        b.label,
        countsInWords([{ state: b.state ?? 'done', value: 1 }]).replace(/^1 /, ''),
        b.ask && 'waits for you',
      )
      take({ id: s.id, item: b.id }, 0, [at, top, wide, h], words)
    }
    const face = whoOf([b.who])
    const across = dense ? SMALL_FACE : 22
    return (
      <PartBlockBox
        // biome-ignore lint/suspicious/noArrayIndexKey: blocks are positional, and nothing keeps two from having one id
        key={`at ${i}`}
        block={b}
        box={[at, top, wide, h]}
        corner={placed.corner ?? 5}
        color={color}
        who={
          face.length && w >= across ? (
            <span className="nui-tl-one">
              <Faces who={face} size={across} />
            </span>
          ) : undefined
        }
      />
    )
  })

  return (
    <>
      <span className="nui-tl-cut" style={{ height: middle + h }}>
        {capsule}
        {blockBoxes}
        {way && blocks ? (
          <span
            className="nui-dashes nui-tl-way"
            style={{ ...put(way[0], Math.max(0, Math.min(f.w, way[0] + way[1]) - way[0]), 2), color: tone }}
          />
        ) : null}
        {way && !blocks ? <Ghost x={way[0]} w={way[1]} h={h} top={top} radius={h / 2} /> : null}
      </span>
      {done && box ? wordsAt([box[0], turn], inkOver(color, f.root)) : null}
      {box ? wordsAt([turn, box[0] + box[1]]) : null}
      {faces ? (
        <span className="nui-tl-faces" style={put(faces.x, faces.end - faces.x, size)}>
          <Faces
            who={who}
            size={size}
            most={faces.shown}
            ink={done && faces.end <= turn ? inkOver(color, f.root) : undefined}
          />
        </span>
      ) : null}
      {lands !== null ? (
        <span className="nui-tl-day" style={{ left: lands, top: middle }}>
          <Disc color={tone} />
        </span>
      ) : null}
      {due !== null ? (
        <span className="nui-tl-day" style={{ left: due, top: middle }}>
          <Diamond />
        </span>
      ) : null}
      {noted ? (
        <span
          className="nui-t-micro nui-keepcase nui-tl-said"
          style={{ left: noteAt, top: middle - 7, color: toneOf(s.noteTone) ?? 'var(--nui-muted)' }}
          data-track={t.id}
        >
          {note}
        </span>
      ) : null}
    </>
  )
}

/** The way from the end of a capsule to the day it lands: its shape in dashes, open where it begins. */
function Ghost({ x, w, h, top, radius }: { x: number; w: number; h: number; top: number; radius: number }): ReactNode {
  const r = Math.min(radius, w) - 0.75
  const [right, bottom] = [w - 0.75, h - 0.75]
  return (
    <svg className="nui-tl-ghost" style={{ left: x, top }} width={w} height={h} aria-hidden="true">
      <path
        d={`M0 .75H${right - r}A${r} ${r} 0 0 1 ${right} ${0.75 + r}V${bottom - r}A${r} ${r} 0 0 1 ${right - r} ${bottom}H0`}
      />
    </svg>
  )
}

// ── What waits in two places ─────────────────────────────────────────────────

/** A dotted line between the blocks that ask with one id, from a lane to the next that has it (parts.items). */
function Links({
  tracks,
  lanes,
  frame: f,
  column,
  spare,
}: {
  tracks: Track[]
  lanes: PlacedLane[]
  frame: Frame
  column: number
  spare: number
}): ReactNode {
  if (!f.real) return null
  const last = new Map<string, { x: number; bottom: number }>()
  const lines: { key: string; d: string }[] = []
  let y = 0
  tracks.forEach((t, i) => {
    const lane = lanes[i]
    const here = new Map<string, { x: number; top: number; bottom: number }>()
    t.spans?.forEach((s, k) => {
      const line = lane.at[k]
      if (line === null || line === undefined || !s.items?.length) return
      placeIn(s, f, lane.h)?.blocks?.forEach(([x, w], n) => {
        const b = s.items?.[n]
        const middle = x + w / 2
        if (!b?.ask || !b.id || here.has(b.id) || middle < 0 || middle > f.w) return
        const at = y + spare / 2 + lane.middles[line]
        here.set(b.id, { x: middle, top: at - lane.h / 2, bottom: at + lane.h / 2 })
      })
    })
    for (const [id, to] of here) {
      const from = last.get(id)
      if (from) {
        const [y1, y2] = [from.bottom + 4, to.top - 4]
        const half = (y1 + y2) / 2
        lines.push({ key: `${id} ${i}`, d: `M${from.x} ${y1}C${from.x} ${half} ${to.x} ${half} ${to.x} ${y2}` })
      }
      last.set(id, { x: to.x, bottom: to.bottom })
    }
    y += lane.height + spare
  })
  if (!lines.length) return null
  return (
    <svg className="nui-tl-links" style={{ left: column }} width={f.w} height={y} aria-hidden="true">
      {lines.map((l) => (
        <path key={l.key} d={l.d} />
      ))}
    </svg>
  )
}

export const TIMELINE_COMPONENTS: Record<string, NodeComponent> = { Timeline }
