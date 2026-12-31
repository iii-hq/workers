/**
 * Countdown and Slider (catalogue 5): the time left until a moment, counted by the host's clock, and a number
 * picked on a track, which follows the finger before the script hears of it.
 */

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
import { catalog } from '../host/catalog'
import { common, hueColor, InVerticalScrollContext, subscribed, toneColor, useFire, useHost } from './core'
import type { NodeComponent, NodeProps } from './node'

const SECOND = 1000
const MINUTE = 60
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

const two = (n: number) => String(n).padStart(2, '0')

const units = new Map<string, Intl.NumberFormat>()
function unit(locale: string, name: 'day' | 'hour' | 'minute', n: number): string {
  const key = `${locale}|${name}`
  let f = units.get(key)
  if (!f) {
    const options = { style: 'unit', unit: name, unitDisplay: 'narrow' } as const
    try {
      f = new Intl.NumberFormat(locale, options)
    } catch {
      f = new Intl.NumberFormat('en-US', options)
    }
    units.set(key, f)
  }
  return f.format(n)
}

/** `03:12`, `1:02:33`, and from 48 hours on `3d 4h`: the whole seconds left. */
export function countdownDigits(left: number, locale: string): string {
  if (left < HOUR) return `${two(Math.floor(left / MINUTE))}:${two(left % MINUTE)}`
  if (left < 2 * DAY)
    return `${Math.floor(left / HOUR)}:${two(Math.floor((left % HOUR) / MINUTE))}:${two(left % MINUTE)}`
  return `${unit(locale, 'day', Math.floor(left / DAY))} ${unit(locale, 'hour', Math.floor((left % DAY) / HOUR))}`
}

/** `in 12 s`, `in 33 min`, `in 1 h 33 min`, `in 3 days`, `now`. */
export function countdownWords(left: number, locale: string): string {
  const say = (n: number, of: 'second' | 'minute' | 'hour' | 'day') => {
    const style = of === 'day' ? 'long' : 'short'
    try {
      return new Intl.RelativeTimeFormat(locale, { numeric: n ? 'always' : 'auto', style }).format(n, of)
    } catch {
      return new Intl.RelativeTimeFormat('en-US', { numeric: n ? 'always' : 'auto', style }).format(n, of)
    }
  }
  if (left < MINUTE) return say(left, 'second')
  if (left < HOUR) return say(Math.floor(left / MINUTE), 'minute')
  if (left >= 2 * DAY) return say(Math.floor(left / DAY), 'day')
  const minutes = Math.floor((left % HOUR) / MINUTE)
  const hours = say(Math.floor(left / HOUR), 'hour')
  return minutes ? `${hours} ${unit(locale, 'minute', minutes).replace(/(\d)(\D)/, '$1 $2')}` : hours
}

/** What a screen reader says: `3 minutes 12 seconds`. */
function spoken(left: number): string {
  const parts: [number, string][] = [
    [Math.floor(left / DAY), 'day'],
    [Math.floor((left % DAY) / HOUR), 'hour'],
    [Math.floor((left % HOUR) / MINUTE), 'minute'],
    [left % MINUTE, 'second'],
  ]
  const said = parts.filter(([n]) => n).map(([n, name]) => `${n} ${name}${n === 1 ? '' : 's'}`)
  return said.slice(0, 2).join(' ') || '0 seconds'
}

function Countdown({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const fire = useFire()
  const { env } = useSyncExternalStore(host.subscribe, host.getState, host.getState)
  const until = p.num('until')
  const from = p.num('from')
  const kind = p.en('kind') ?? 'digits'
  const [now, setNow] = useState(() => host.clock())
  const node = p.node
  const left = until === null ? 0 : Math.max(0, Math.ceil((until - now) / SECOND))
  /** The `until` whose end was told, or that had passed when it came. */
  const told = useRef<number | null>(until !== null && until <= now ? until : null)
  const given = useRef(until)
  if (given.current !== until) {
    given.current = until
    if (until !== null && until <= host.clock()) told.current = until
  }

  // Each second of what is left, on the second it changes; the bar and the ring move with it.
  useEffect(() => {
    if (until === null || !env.visible) return
    const rest = until - host.clock()
    if (rest <= 0) {
      if (now < until) setNow(host.clock())
      return
    }
    const timer = setTimeout(() => setNow(host.clock()), (rest % SECOND) + 10)
    return () => clearTimeout(timer)
  }, [until, env.visible, now, host])

  useEffect(() => {
    if (until === null || left > 0 || !env.visible || told.current === until) return
    told.current = until
    if (subscribed(p, 'end')) fire(node, 'end')
  })

  if (until === null) return null
  const color = hueColor(p.en('hue')) ?? 'var(--nui-blue)'
  const share = from === null || from >= until ? null : Math.min(1, Math.max(0, (until - now) / (until - from)))
  const role = p.en('role') ?? 'body'
  const ink = toneColor(p.en('tone')) ?? 'var(--nui-text)'

  if (kind === 'bar') {
    const attrs = common(p, parent, 'nui-count-bar', {}, { padding: 'outside' })
    return (
      <div {...attrs} role="timer" aria-label={attrs['aria-label'] ?? spoken(left)}>
        <span style={{ width: `${share === null ? 0 : (1 - share) * 100}%`, background: color }} />
      </div>
    )
  }
  if (kind === 'text') {
    const attrs = common(p, parent, `nui-count-text nui-t-${role} nui-tnum`, { color: ink })
    return (
      <span {...attrs} role="timer">
        {countdownWords(left, env.locale)}
      </span>
    )
  }
  const digits = countdownDigits(left, env.locale)
  if (kind === 'ring') {
    const size = Math.max(32, p.num('size') ?? 112)
    const stroke = Math.max(3, size * 0.07)
    const r = (size - stroke) / 2
    const round = 2 * Math.PI * r
    const attrs = common(p, parent, 'nui-gauge')
    const font = Math.min(size * 0.26, ((size - stroke * 4) / digits.length) * 1.6)
    return (
      <div {...attrs} role="timer" aria-label={attrs['aria-label'] ?? spoken(left)}>
        <div className="nui-gauge-dial" style={{ width: size, height: size }}>
          <svg width={size} height={size} aria-hidden="true" focusable="false">
            <circle className="nui-gauge-track" cx={size / 2} cy={size / 2} r={r} style={{ strokeWidth: stroke }} />
            {share ? (
              // From the top backwards: the gap opens clockwise.
              <circle
                className="nui-gauge-arc nui-count-arc"
                cx={size / 2}
                cy={size / 2}
                r={r}
                transform={`rotate(-90 ${size / 2} ${size / 2}) translate(0 ${size}) scale(1 -1)`}
                style={{ stroke: color, strokeWidth: stroke, strokeDasharray: `${round * share} ${round}` }}
              />
            ) : null}
          </svg>
          <div className="nui-gauge-face">
            <span className="nui-gauge-text nui-tnum" style={{ fontSize: font, lineHeight: 1.1, color: ink }}>
              {digits}
            </span>
          </div>
        </div>
      </div>
    )
  }
  const size = p.num('size')
  const big: CSSProperties =
    size === null
      ? {}
      : { fontSize: Math.min(120, Math.max(16, size)), lineHeight: 1.1, fontWeight: 500, letterSpacing: '-0.06em' }
  const attrs = common(p, parent, `nui-count-digits nui-t-${role} nui-tnum`, { color: ink, ...big })
  return (
    <span {...attrs} role="timer" aria-label={attrs['aria-label'] ?? spoken(left)}>
      {digits}
    </span>
  )
}

/** How many decimals a number is written with. */
const decimals = (n: number) => String(n).split('.')[1]?.length ?? 0
const THUMB = 20
/** How far a drag goes on at a mark it crosses, px. */
const HOLD = 8

function Slider({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const scrolls = useContext(InVerticalScrollContext)
  const node = p.node
  const min = p.num('min') ?? 0
  const max = p.num('max') ?? 100
  const range = max - min
  const step = p.num('step')
  const enabled = p.bool('enabled')
  const given = p.num('value') ?? 0
  const label = p.str('label')
  const [held, setHeld] = useState<{ value: number; given: number; finger: boolean } | null>(null)
  const track = useRef<HTMLDivElement>(null)
  const heard = subscribed(p, 'change') || subscribed(p, 'commit')
  const live = heard && enabled && range > 0

  // What was let go stays until the script sets the value again.
  const value = held && (held.finger || held.given === given) ? held.value : given
  const at = range > 0 ? Math.min(1, Math.max(0, (value - min) / range)) : 0
  const rawMarks = p.raw('marks')
  const marks = (Array.isArray(rawMarks) ? rawMarks : [])
    .filter((m): m is number => typeof m === 'number' && m >= min && m <= max)
    .slice(0, catalog.limits.maxSliderMarks)

  const settle = (v: number): number => {
    const inside = Math.min(max, Math.max(min, v))
    if (!step || step <= 0) return Math.round((inside / range) * 1000) * (range / 1000)
    const n = min + Math.round((inside - min) / step) * step
    const last = n > max || max - inside < Math.abs(n - inside) ? max : n
    return Number(last.toFixed(Math.max(decimals(min), decimals(step), last === max ? decimals(max) : 0)))
  }
  const move = (v: number) => {
    const next = settle(v)
    if (next === value) return next
    setHeld({ value: next, given, finger: true })
    fire(node, 'change', [next])
    return next
  }
  const under = (e: PointerEvent): number => {
    const box = track.current?.getBoundingClientRect()
    if (!box || box.width <= THUMB) return value
    // Drawn smaller or larger than it is (a preview scaled down), the finger is too.
    const scale = box.width / (track.current?.offsetWidth || box.width)
    const start =
      getComputedStyle(track.current as Element).direction === 'rtl' ? box.right - e.clientX : e.clientX - box.left
    const x = (start / scale - THUMB / 2) / (box.width / scale - THUMB)
    const near = marks.find((m) => Math.abs((m - min) / range - x) * (box.width / scale - THUMB) < HOLD)
    return near ?? min + x * range
  }
  const letGo = (v: number) => {
    setHeld({ value: v, given, finger: false })
    fire(node, 'commit', [v])
  }
  const onKeyDown = (e: KeyboardEvent) => {
    const by = step && step > 0 ? step : range / 20
    const to = {
      ArrowRight: value + by,
      ArrowUp: value + by,
      ArrowLeft: value - by,
      ArrowDown: value - by,
      Home: min,
      End: max,
    }[e.key]
    if (to === undefined) return
    e.preventDefault()
    letGo(move(to))
  }
  const attrs = common(p, parent, 'nui-slider', {}, { padding: 'outside' })
  const fill = hueColor(p.en('hue')) ?? 'var(--nui-text)'
  const place = (share: number) => `calc(${THUMB / 2}px + (100% - ${THUMB}px) * ${share})`
  return (
    <div
      {...attrs}
      data-disabled={!enabled || undefined}
      data-label={label !== null || undefined}
      style={{ ...attrs.style, touchAction: live ? (scrolls ? 'pan-y' : 'none') : undefined }}
    >
      {label !== null ? (
        <div className="nui-slider-words" aria-hidden="true">
          <span className="nui-t-smallStrong nui-tnum" style={{ left: `${at * 100}%`, translate: `${-at * 100}% 0` }}>
            {label}
          </span>
        </div>
      ) : null}
      <div
        ref={track}
        className="nui-slider-track"
        role="slider"
        tabIndex={live ? 0 : -1}
        aria-label={attrs['aria-label']}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={value}
        aria-valuetext={label ?? undefined}
        aria-disabled={!enabled || undefined}
        aria-readonly={!heard || undefined}
        onKeyDown={live ? onKeyDown : undefined}
        onClick={(e) => e.stopPropagation()}
        onPointerDown={
          live
            ? (e) => {
                e.stopPropagation()
                e.currentTarget.setPointerCapture(e.pointerId)
                const next = settle(under(e))
                setHeld({ value: next, given, finger: true })
                if (next !== value) fire(node, 'change', [next])
              }
            : undefined
        }
        onPointerMove={(e) => {
          if (held?.finger) move(under(e))
        }}
        onPointerUp={() => {
          if (held?.finger) letGo(held.value)
        }}
        onPointerCancel={() => setHeld(null)}
      >
        <span className="nui-slider-rail" />
        <span className="nui-slider-fill" style={{ width: place(at), background: fill }} />
        {marks.map((m) => {
          const share = (m - min) / range
          return (
            <span
              key={m}
              className="nui-slider-mark"
              style={{
                left: place(share),
                background: share <= at ? fill : 'var(--nui-canvas)',
                borderColor: share <= at ? fill : undefined,
              }}
            />
          )
        })}
        <span className="nui-slider-thumb" style={{ left: place(at) }} />
      </div>
    </div>
  )
}

export const COUNT_COMPONENTS: Record<string, NodeComponent> = { Countdown, Slider }
