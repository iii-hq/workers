// After T3 Code's `slides.tsx`: see NOTICE.
import { type CSSProperties, type ReactNode, useEffect, useRef } from 'react'
import type { Family, Report } from '../../../src/report/types'
import { familyColor, Logo } from './families'
import * as format from './format'
import { useLocale } from './format'
import { useStableCallback } from './hooks'
import { clamp, d, prefersReducedMotion, transportBottom, type Vp } from './stage'

/** Slows down like a wheel that stops. */
export const easeOut = (t: number) => 1 - (1 - t) ** 4

/** Moves to the next line in one piece, and only breaks when no line is wide enough for it. */
export function Key({ children }: { readonly children: ReactNode }) {
  return <span style={{ color: 'var(--hg-accent)', display: 'inline-block' }}>{children}</span>
}

export function Count({
  to,
  ms = 140,
  dur = 950,
  ease = easeOut,
  fmt,
}: {
  readonly to: number
  readonly ms?: number
  readonly dur?: number
  readonly ease?: (t: number) => number
  readonly fmt?: (v: number) => string
}) {
  const spanRef = useRef<HTMLSpanElement>(null)
  const formatValue = useStableCallback((value: number) =>
    fmt ? fmt(value) : Math.round(value).toLocaleString('en-US'),
  )
  const initialVal = prefersReducedMotion() ? to : 0
  const initialText = fmt ? fmt(initialVal) : Math.round(initialVal).toLocaleString('en-US')

  useEffect(() => {
    const el = spanRef.current
    if (!el) return
    if (prefersReducedMotion()) {
      el.textContent = formatValue(to)
      return
    }
    let raf = 0
    let start = 0
    let lastText = el.textContent ?? ''
    const tick = (now: number) => {
      if (!start) start = now
      const t = clamp(0, (now - start - ms) / dur, 1)
      const nextText = formatValue(to * ease(t))
      if (nextText !== lastText) {
        lastText = nextText
        el.textContent = nextText
      }
      if (t < 1) raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  }, [to, ms, dur, ease, formatValue])

  return <span ref={spanRef}>{initialText}</span>
}

/** A total that counts up inside a sentence. The final number holds the width. */
export function Total({ value }: { readonly value: number }) {
  const locale = useLocale()
  const shown = Math.round(value)
  return (
    <span
      style={{
        position: 'relative',
        display: 'inline-block',
        whiteSpace: 'nowrap',
        fontVariantNumeric: 'tabular-nums',
      }}
    >
      <span aria-hidden="true" style={{ visibility: 'hidden' }}>
        {format.count(shown, locale)}
      </span>
      <span style={{ position: 'absolute', inset: 0, textAlign: 'right' }}>
        <Count to={shown} ms={300} dur={1500} fmt={(n) => format.count(Math.round(n), locale)} />
      </span>
    </span>
  )
}

/** Counts the marks a sweep has passed. 'marks' are places on its way, from 0 to 1. */
export function Passed({
  marks,
  delay,
  duration,
  zeros = false,
}: {
  readonly marks: readonly number[]
  /** Fills the empty places with faint zeros, for a count inside a sentence. */
  readonly zeros?: boolean
  readonly delay: number
  readonly duration: number
}) {
  const locale = useLocale()
  const ref = useRef<HTMLSpanElement>(null)
  const zerosRef = useRef<HTMLSpanElement>(null)
  const sorted = [...marks].sort((a, b) => a - b).join(' ')
  const total = format.count(marks.length, locale)
  useEffect(() => {
    const element = ref.current
    if (!element || prefersReducedMotion()) return
    const places = sorted.split(' ').map(Number)
    let frame = 0
    let start = 0
    const tick = (now: number) => {
      if (start === 0) start = now
      const at = (now - start - delay) / duration
      const shown = at >= 1 ? total : format.count(places.filter((place) => place <= at).length, locale)
      element.textContent = shown
      if (zerosRef.current) {
        zerosRef.current.textContent = '0'.repeat(Math.max(0, total.length - shown.length))
      }
      if (at < 1) frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(frame)
  }, [sorted, total, delay, duration, locale])
  // The final number holds the width, so the words after it stay put.
  return (
    <span
      style={{
        position: 'relative',
        display: 'inline-block',
        whiteSpace: 'nowrap',
        fontVariantNumeric: 'tabular-nums',
      }}
    >
      <span aria-hidden="true" style={{ visibility: 'hidden' }}>
        {total}
      </span>
      <span style={{ position: 'absolute', inset: 0, textAlign: 'right' }}>
        {zeros ? <span ref={zerosRef} aria-hidden="true" style={{ opacity: 0.22 }} /> : null}
        <span ref={ref}>{prefersReducedMotion() ? total : format.count(0, locale)}</span>
      </span>
    </span>
  )
}

export const headlineSize = ({ w, h, portrait }: Vp) =>
  portrait ? clamp(36, Math.min(w * 0.122, h * 0.066), 84) : clamp(40, Math.min(w * 0.063, h * 0.112), 132)

/** One sentence on top and one chart that takes all the room left above the controls. */
export function Slide({
  vp,
  title,
  line,
  bleed = false,
  children,
}: {
  readonly vp: Vp
  readonly title: ReactNode
  readonly line?: ReactNode
  /** The chart runs to both edges of the screen. */
  readonly bleed?: boolean
  readonly children: ReactNode
}) {
  const { h, m, portrait } = vp
  return (
    <div
      className="hz-abs"
      style={{
        inset: `${vp.top}px 0 ${Math.round(transportBottom(h) + 48 + (portrait ? 26 : 22))}px`,
        display: 'flex',
        flexDirection: 'column',
      }}
    >
      <div style={{ padding: `0 ${m}px`, flex: 'none' }}>
        <h2
          style={{
            margin: 0,
            marginLeft: '-0.03em',
            fontSize: headlineSize(vp),
            fontWeight: 700,
            lineHeight: 1,
            letterSpacing: '-0.05em',
            textWrap: 'balance',
            maxWidth: portrait ? undefined : '15.5em',
          }}
        >
          <span className="hz-mask">
            <span className="hz-up" style={d(120)}>
              {title}
            </span>
          </span>
        </h2>
        {line ? (
          <div
            className="hz-fade"
            style={{
              display: 'flex',
              flexWrap: 'wrap',
              alignItems: 'center',
              gap: portrait ? '10px 12px' : '10px 18px',
              marginTop: portrait ? 14 : clamp(10, h * 0.02, 22),
              ...d(320),
            }}
          >
            <p className="hz-statement">{line}</p>
          </div>
        ) : null}
      </div>
      <div
        style={{
          flex: 1,
          minHeight: 0,
          display: 'flex',
          flexDirection: 'column',
          marginTop: clamp(16, h * 0.034, 40),
          padding: bleed ? undefined : `0 ${m}px`,
        }}
      >
        {children}
      </div>
    </div>
  )
}

export const labelSize = (vp: Vp) => (vp.portrait ? 13 : clamp(13, vp.w * 0.0112, 18))

export function Label({
  vp,
  strong = false,
  style,
  children,
}: {
  readonly vp: Vp
  readonly strong?: boolean
  readonly style?: CSSProperties | undefined
  readonly children: ReactNode
}) {
  return (
    <span
      style={{
        fontSize: labelSize(vp),
        fontWeight: 600,
        lineHeight: 1.2,
        letterSpacing: '-0.01em',
        whiteSpace: 'nowrap',
        color: strong ? 'var(--hg-ink)' : 'var(--hg-dim)',
        ...style,
      }}
    >
      {children}
    </span>
  )
}

export const WITH_LOGO = { display: 'inline-flex', alignItems: 'baseline', gap: '0.4em' } as const

/** A name in a headline behind its logo, which stands as tall as the capitals. */
export function Named({
  family,
  dark = false,
  color = familyColor(family, dark),
  long = false,
  children,
}: {
  readonly family: Family
  readonly dark?: boolean
  readonly color?: string
  /** A name that can be wider than a phone. It breaks only when it has no line it fits on. */
  readonly long?: boolean
  readonly children: ReactNode
}) {
  return (
    <span
      style={{
        color,
        ...(long
          ? {
              display: 'inline-block',
              maxWidth: '100%',
              overflowWrap: 'break-word',
              // Balanced lines would split "GPT-5.3" at its hyphen.
              textWrap: 'wrap',
            }
          : { whiteSpace: 'nowrap' }),
      }}
    >
      <Logo
        family={family}
        style={{
          display: 'inline-block',
          width: '0.76em',
          height: '0.76em',
          marginRight: '0.16em',
          verticalAlign: '-0.02em',
        }}
      />
      {children}
    </span>
  )
}

/** Labels under a row of columns. Drops every other one when they would touch. */
export function Axis({
  vp,
  labels,
  strong,
}: {
  readonly vp: Vp
  readonly labels: readonly string[]
  readonly strong?: ReadonlySet<number>
}) {
  const room = (vp.w - vp.m * 2) / labels.length
  const longest = Math.max(...labels.map((label) => label.length))
  const every = Math.max(1, Math.ceil((longest * labelSize(vp) * 0.6 + 6) / room))
  const near = (index: number) =>
    strong !== undefined && [...strong].some((at) => at !== index && Math.abs(at - index) < every)
  return (
    <div style={{ display: 'flex', flex: 'none', marginTop: 10 }}>
      {labels.map((label, index) => (
        <span key={label + String(index)} style={{ flex: 1, minWidth: 0, display: 'flex', justifyContent: 'center' }}>
          {strong?.has(index) || (index % every === 0 && !near(index)) ? (
            <Label vp={vp} strong={strong?.has(index) ?? false}>
              {label}
            </Label>
          ) : null}
        </span>
      ))}
    </div>
  )
}

export const barLabel = (start: string, report: Report, locale: string) =>
  report.unit === 'month' ? format.shortMonth(start, locale) : format.shortDay(start, locale)

export const HOUR_MS = 3_600_000

export const DAY_MS = 86_400_000

export const periodName = (start: string, report: Report, locale: string) =>
  report.unit === 'month'
    ? format.longMonth(start, locale)
    : `${report.unit === 'week' ? 'the week of ' : ''}${format.longDay(start, locale)}`

/** The words for one, or the children for any other number. */
export function Plural({
  n,
  one,
  children,
}: {
  readonly n: number
  readonly one: ReactNode
  readonly children: ReactNode
}) {
  return n === 1 ? one : children
}
