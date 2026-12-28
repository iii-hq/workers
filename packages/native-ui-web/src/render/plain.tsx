/**
 * The plain parts: Gauge, Meter, Steps, Avatar and Timestamp (Chart is in plain-chart.tsx) with typed props and no
 * host, so a page can use them as React components (`@iii-dev/native-ui-web/parts`). The node renderers of data.tsx
 * and rich.tsx draw with the same ones. Nothing here may import the catalogue, the icons or the host.
 */

import {
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { HUES, hueColor, hueText, mix } from './colors'
import {
  arcPath,
  barCorner,
  clamp,
  doneLink,
  fmt,
  focusStep,
  gaugeLevel,
  meterParts,
  meterValues,
  percent,
  quietStep,
  type Step,
  type StepState,
  stepStateName,
} from './data-pure'
import { type PartProps, rootProps, useBox } from './plain-chart'
import { formatTime, fullTime, refreshDelay, type TimeStyle } from './timefmt'

// ── Gauge ────────────────────────────────────────────────────────────────────

export interface GaugeProps extends PartProps {
  /** 0..1, clamped. */
  value: number
  /** Default ring. */
  kind?: 'ring' | 'half'
  /** The width in px (64); a half gauge is about half as tall. */
  size?: number
  /** Small and muted: inside a ring of 64 px or more, else under the dial. */
  label?: string | null
  /** In the middle; by default the value as a whole percent. */
  text?: string | null
  /** `[warn]` or `[warn, danger]`: at or past one the arc takes that tone. */
  thresholds?: readonly number[]
  /** The arc's CSS colour under the thresholds. */
  color?: string | null
}

export function Gauge(props: GaugeProps): ReactNode {
  const value = clamp(props.value, 0, 1)
  const half = props.kind === 'half'
  const size = Math.max(8, props.size ?? 64)
  const label = props.label?.trim() ? props.label : null
  const shown = props.text ?? percent(value)
  const level = gaugeLevel(value, [...(props.thresholds ?? [])])
  const color =
    level === 2
      ? 'var(--nui-destructive-text)'
      : level === 1
        ? 'var(--nui-warning)'
        : (props.color ?? 'var(--nui-text-secondary)')
  const stroke = Math.max(4, size * 0.1)
  const r = (size - stroke) / 2
  const c = size / 2
  const height = half ? Number((size * 0.55).toFixed(2)) : size
  const labelInside = !half && size >= 64
  const textStyle: CSSProperties = {
    fontSize: size * 0.22,
    lineHeight: `${size * 0.27}px`,
    padding: `0 ${stroke + 2}px`,
  }
  let arc: ReactNode = null
  if (value > 0) {
    arc = half ? (
      <path
        className="nui-gauge-arc"
        d={arcPath(c, c, r, 180, 180 + 180 * value)}
        style={{ stroke: color, strokeWidth: stroke }}
      />
    ) : value >= 1 ? (
      <circle className="nui-gauge-arc" cx={c} cy={c} r={r} style={{ stroke: color, strokeWidth: stroke }} />
    ) : (
      <path
        className="nui-gauge-arc"
        d={arcPath(c, c, r, -90, -90 + 360 * value)}
        style={{ stroke: color, strokeWidth: stroke }}
      />
    )
  }
  return (
    <div
      {...rootProps('nui-gauge', props)}
      role="img"
      aria-label={props['aria-label'] ?? (label ? `${label}, ${percent(value)}` : percent(value))}
      data-kind={half ? 'half' : 'ring'}
      data-level={level}
    >
      <div className="nui-gauge-dial" style={{ width: size, height }}>
        <svg width={size} height={height} aria-hidden="true" focusable="false">
          {half ? (
            <path className="nui-gauge-track" d={arcPath(c, c, r, 180, 360)} style={{ strokeWidth: stroke }} />
          ) : (
            <circle className="nui-gauge-track" cx={c} cy={c} r={r} style={{ strokeWidth: stroke }} />
          )}
          {arc}
        </svg>
        <div className="nui-gauge-face">
          <span className="nui-gauge-text" style={textStyle}>
            {shown}
          </span>
          {labelInside && label ? <span className="nui-t-micro nui-keepcase nui-gauge-label">{label}</span> : null}
        </div>
      </div>
      {!labelInside && label ? <span className="nui-t-micro nui-keepcase nui-gauge-label">{label}</span> : null}
    </div>
  )
}

// ── Meter ────────────────────────────────────────────────────────────────────

export interface MeterSegment {
  /** Negative and not a number count as 0. */
  value: number
  /** A CSS colour. */
  color: string
  label?: string | null
}

export interface MeterProps extends PartProps {
  segments: readonly MeterSegment[]
  /** The whole bar; without it (or not above 0) the segments' sum. */
  max?: number | null
  /** The bar's height in px (8). */
  thickness?: number
  /** A row under the bar: each segment's colour, name and value. */
  legend?: boolean
}

export function Meter(props: MeterProps): ReactNode {
  const { segments, max = null } = props
  const values = meterValues(
    segments.map((s) => s.value),
    segments.length,
  )
  const [barRef, box] = useBox({ w: 320, h: 8 })
  const thickness = Math.max(1, props.thickness ?? 8)
  const total = max !== null && max > 0 ? max : values.reduce((a, b) => a + b, 0)
  const description = [
    ...values.map((v, i) => [segments[i].label, fmt(v)].filter(Boolean).join(' ')),
    `total ${fmt(total)}`,
  ].join(', ')
  // The segments in turn, 2 px of the background between them, then what is left as the track. Their corners are 2 px, or a
  // third of the shorter side where that is less (a mark 3 px wide: 1): a radius in % would be an ellipse.
  const share = (px: number) => `${Number(((px / box.w) * 100).toFixed(3))}%`
  const pieces = meterParts(values, max, box.w).map(({ segment, from, width }) => {
    const place: CSSProperties = {
      insetInlineStart: share(from),
      width: share(width),
      borderRadius: Number(barCorner(width, thickness, 1 / 3).toFixed(3)),
    }
    if (segment === null)
      return <span key="track" className="nui-meter-piece nui-meter-track" data-track="" style={place} />
    return (
      <span
        key={segment}
        className="nui-meter-piece"
        data-segment={segment}
        style={{ ...place, background: segments[segment].color }}
      />
    )
  })
  return (
    <div {...rootProps('nui-meter', props)} role="img" aria-label={props['aria-label'] ?? description}>
      <div ref={barRef} className="nui-meter-bar" style={{ height: thickness }}>
        {pieces}
      </div>
      {props.legend && values.length ? (
        <div className="nui-data-legend nui-meter-legend">
          {values.map((v, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: segments are positional
            <span key={i} className="nui-data-legend-item nui-t-small">
              <span className="nui-dot8" style={{ background: segments[i].color }} />
              {segments[i].label ? <span>{segments[i].label}</span> : null}
              <span className="nui-data-legend-value nui-tnum">{fmt(v)}</span>
            </span>
          ))}
        </div>
      ) : null}
    </div>
  )
}

// ── Steps ────────────────────────────────────────────────────────────────────

/**
 * A step's 20 px marker: done, a filled success circle with a check; active, a 2 px ring in the ink around a filled
 * centre; pending, a 1.5 px ring in the control edge; blocked, a warning ring with a pause; failed, a filled
 * destructive circle with an ×; skipped, a faint ring with a dash.
 */
export function StepMarker({ state }: { state: StepState }): ReactNode {
  let inner: ReactNode
  switch (state) {
    case 'done':
      inner = (
        <>
          <circle cx={10} cy={10} r={10} style={{ fill: 'var(--nui-success)' }} />
          <path d="M6 10.25L8.75 13L14 7.25" className="nui-step-mark" style={{ stroke: 'var(--nui-canvas)' }} />
        </>
      )
      break
    case 'active':
      inner = (
        <>
          <circle
            cx={10}
            cy={10}
            r={9}
            className="nui-step-ring"
            style={{ stroke: 'var(--nui-text)', strokeWidth: 2 }}
          />
          <circle cx={10} cy={10} r={4} style={{ fill: 'var(--nui-text)' }} />
        </>
      )
      break
    case 'blocked':
      inner = (
        <>
          <circle
            cx={10}
            cy={10}
            r={9.25}
            className="nui-step-ring"
            style={{ stroke: 'var(--nui-warning)', strokeWidth: 1.5 }}
          />
          <path d="M8.25 7V13M11.75 7V13" className="nui-step-mark" style={{ stroke: 'var(--nui-warning)' }} />
        </>
      )
      break
    case 'failed':
      inner = (
        <>
          <circle cx={10} cy={10} r={10} style={{ fill: 'var(--nui-destructive)' }} />
          <path d="M7 7L13 13M13 7L7 13" className="nui-step-mark" style={{ stroke: 'var(--nui-canvas)' }} />
        </>
      )
      break
    case 'skipped':
      inner = (
        <>
          <circle
            cx={10}
            cy={10}
            r={9.25}
            className="nui-step-ring"
            style={{ stroke: 'var(--nui-faint)', strokeWidth: 1.5 }}
          />
          <path d="M6.5 10H13.5" className="nui-step-mark" style={{ stroke: 'var(--nui-faint)' }} />
        </>
      )
      break
    default:
      // A pending ring is a control's edge, not a hairline: it must show on the canvas (as on Android).
      inner = (
        <circle
          cx={10}
          cy={10}
          r={9.25}
          className="nui-step-ring"
          style={{ stroke: 'var(--nui-input-edge)', strokeWidth: 1.5 }}
        />
      )
  }
  return (
    <svg
      className="nui-step-marker"
      width={20}
      height={20}
      viewBox="0 0 20 20"
      data-state={state}
      aria-hidden="true"
      focusable="false"
    >
      {inner}
    </svg>
  )
}

export interface StepTileProps {
  state: StepState
  /** What the step is; a done step shows a check instead. */
  icon: ReactNode
  /** How far the active step is, 0..1: its ring fills. */
  progress?: number | null
}

/** A step's 44 px tile, for `marker`: done, filled with a check; active, its icon in a ring that fills; else outlined. */
export function StepTile({ state, icon, progress }: StepTileProps): ReactNode {
  const part = state === 'active' ? clamp(progress ?? 0, 0, 1) * 100 : 0
  return (
    <span className="nui-step-tile" data-state={state} aria-hidden="true">
      {part > 0 ? (
        <svg className="nui-step-fill" viewBox="0 0 44 44" aria-hidden="true">
          <rect x={1.5} y={1.5} width={41} height={41} rx={10.5} pathLength={100} strokeDasharray={`${part} 100`} />
        </svg>
      ) : null}
      {state === 'done' ? (
        <svg width={20} height={20} viewBox="0 0 20 20" aria-hidden="true">
          <path d="M5 10.5L8.5 14L15 6.5" className="nui-step-mark" />
        </svg>
      ) : (
        icon
      )}
    </span>
  )
}

export interface StepsProps extends PartProps {
  steps: readonly Step[]
  /** Default vertical. */
  axis?: 'horizontal' | 'vertical'
  /** Titles only: no detail, no progress. */
  compact?: boolean
  /** A step was tapped; with it each step is a button. */
  onSelect?: (index: number) => void
  /** Horizontal: the line that leads to the active step is drawn as done, not only the ones between done steps. */
  reached?: boolean
  /** Drawn instead of the 20 px `StepMarker`. */
  marker?: (step: Step, index: number) => ReactNode
}

/** A step's tap: a button when there is one, else `role`. */
export function stepTap(tap: ((i: number) => void) | undefined, index: number, role?: string) {
  if (!tap) return { role }
  return {
    role: 'button',
    tabIndex: 0,
    onClick: () => tap(index),
    onKeyDown: (e: ReactKeyboardEvent<HTMLElement>) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault()
        tap(index)
      }
    },
  }
}

const defaultMarker = (step: Step) => <StepMarker state={step.state} />

export function Steps(props: StepsProps): ReactNode {
  const { steps, compact = false, onSelect, marker = defaultMarker } = props
  const horizontal = props.axis === 'horizontal'
  return (
    <div
      {...rootProps('nui-steps', props)}
      data-axis={horizontal ? 'horizontal' : 'vertical'}
      role={onSelect ? 'group' : 'list'}
    >
      {horizontal ? (
        <HorizontalSteps
          steps={steps}
          compact={compact}
          reached={props.reached ?? false}
          onSelect={onSelect}
          marker={marker}
        />
      ) : (
        steps.map((step, i) => {
          const last = i === steps.length - 1
          const active = step.state === 'active'
          const progress = step.progress ?? null
          return (
            <div
              // biome-ignore lint/suspicious/noArrayIndexKey: steps are positional
              key={i}
              className="nui-step"
              data-index={i}
              data-state={step.state}
              {...stepTap(onSelect, i, 'listitem')}
            >
              <div className="nui-step-rail">
                {marker(step, i)}
                {last ? null : <span className="nui-step-link" data-done={doneLink(steps, i) || undefined} />}
              </div>
              <div className="nui-step-body" data-last={last || undefined}>
                <span
                  className={`${active ? 'nui-t-strong' : 'nui-t-body'} nui-step-title`}
                  data-quiet={quietStep(step.state) || undefined}
                  data-skipped={step.state === 'skipped' || undefined}
                >
                  {step.title}
                  <span className="nui-sr">, {stepStateName(step.state)}</span>
                </span>
                {!compact && active && progress !== null ? (
                  <span
                    className="nui-step-progress"
                    role="progressbar"
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={Math.round(clamp(progress, 0, 1) * 100)}
                  >
                    <span style={{ width: `${clamp(progress, 0, 1) * 100}%` }} />
                  </span>
                ) : null}
                {!compact && step.detail ? <span className="nui-t-small nui-step-detail">{step.detail}</span> : null}
              </div>
            </div>
          )
        })
      )}
    </div>
  )
}

function HorizontalSteps({
  steps,
  compact,
  reached,
  onSelect,
  marker,
}: {
  steps: readonly Step[]
  compact: boolean
  reached: boolean
  onSelect: ((i: number) => void) | undefined
  marker: (step: Step, index: number) => ReactNode
}): ReactNode {
  const scroller = useRef<HTMLDivElement | null>(null)
  const focus = focusStep(steps)
  const link = (i: number) =>
    doneLink(steps, i) || (reached && steps[i].state === 'done' && steps[i + 1]?.state === 'active')
  // When the steps do not fit, the active one in view: its slot as near the middle as the row allows.
  useLayoutEffect(() => {
    const el = scroller.current
    if (!el || el.scrollWidth <= el.clientWidth) return
    const child = el.children[focus] as HTMLElement | undefined
    if (!child) return
    const left = child.offsetLeft - el.offsetLeft + child.offsetWidth / 2 - el.clientWidth / 2
    el.scrollLeft = clamp(left, 0, el.scrollWidth - el.clientWidth)
  }, [focus])
  return (
    <div className="nui-steps-row" ref={scroller}>
      {steps.map((step, i) => {
        const active = step.state === 'active'
        const before = i === 0 ? 'transparent' : link(i - 1) ? 'var(--nui-success)' : 'var(--nui-hairline)'
        const after = i === steps.length - 1 ? 'transparent' : link(i) ? 'var(--nui-success)' : 'var(--nui-hairline)'
        return (
          <div
            // biome-ignore lint/suspicious/noArrayIndexKey: steps are positional
            key={i}
            className="nui-hstep"
            data-index={i}
            data-state={step.state}
            {...stepTap(onSelect, i, 'listitem')}
          >
            <div className="nui-hstep-track">
              <span className="nui-hstep-line" data-side="before" style={{ background: before }} />
              {marker(step, i)}
              <span className="nui-hstep-line" data-side="after" style={{ background: after }} />
            </div>
            <span
              className={`${active ? 'nui-t-smallStrong' : 'nui-t-small'} nui-step-title nui-hstep-title`}
              data-quiet={quietStep(step.state) || undefined}
              data-skipped={step.state === 'skipped' || undefined}
            >
              {step.title}
              <span className="nui-sr">, {stepStateName(step.state)}</span>
            </span>
            {!compact && step.detail ? (
              <span className="nui-t-micro nui-keepcase nui-hstep-detail">{step.detail}</span>
            ) : null}
          </div>
        )
      })}
    </div>
  )
}

// ── Avatar ───────────────────────────────────────────────────────────────────

/** The first letter of the first and of the last word, uppercased; one letter for one word. */
export function initialsOf(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean)
  if (!words.length) return ''
  const letter = (w: string) => (Array.from(w)[0] ?? '').toUpperCase()
  return words.length === 1 ? letter(words[0]) : letter(words[0]) + letter(words[words.length - 1])
}

/** The hue of a name with hue none: index 1 + (the sum of its UTF-16 code units mod 6); null without a name. */
export function hueOfName(name: string): (typeof HUES)[number] | null {
  if (!name.trim()) return null
  let sum = 0
  for (let i = 0; i < name.length; i++) sum += name.charCodeAt(i)
  return HUES[sum % HUES.length]
}

export interface AvatarProps extends PartProps {
  /** Its initials, its colour and its accessible name. */
  name: string
  /** px (32). */
  size?: number
  /** Default circle. */
  shape?: 'circle' | 'rounded'
  /** An image's URL; the icon or the initials when it does not load. */
  image?: string | null
  /** Drawn instead of the initials. */
  icon?: ReactNode
  /** The face's CSS colour, tinted behind the content; by default the name's hue. */
  color?: string | null
  /** The initials' and the icon's CSS colour; by default `color`, or the name's hue as text. */
  textColor?: string | null
  /** A dot's CSS colour at the bottom right. */
  status?: string | null
  /** Drawn at the bottom right over the face, instead of the status dot. */
  badge?: ReactNode
  /** With it the avatar is a button. */
  onPress?: () => void
}

/** Who has neither an image, an icon nor a name. */
function Person({ size }: { size: number }): ReactNode {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" focusable="false">
      <circle cx={12} cy={8} r={4} />
      <path d="M4 20c0-3.3 3.6-6 8-6s8 2.7 8 6v1H4z" />
    </svg>
  )
}

export interface AvatarFaceProps extends Pick<AvatarProps, 'name' | 'image' | 'icon' | 'color' | 'textColor'> {
  /** px. */
  size: number
  /** The corners, in px; a circle by default. */
  radius?: number
}

/** What an avatar shows inside its shape: the image, the icon or the initials. */
export function AvatarFace(props: AvatarFaceProps): ReactNode {
  const { name, icon, size, radius = size / 2 } = props
  const [broken, setBroken] = useState<string | null>(null)
  const image = props.image && props.image !== broken ? props.image : null
  const hue = hueOfName(name)
  const initials = initialsOf(name)
  const tint = props.color ?? hueColor(hue)
  const ink = props.textColor ?? props.color ?? hueText(hue)
  const face: CSSProperties = tint
    ? { background: mix(tint, 16), color: ink ?? tint, borderRadius: radius }
    : { background: 'var(--nui-elevated)', color: props.textColor ?? 'var(--nui-muted)', borderRadius: radius }
  let content: ReactNode
  if (image)
    content = <img className="nui-avatar-img" src={image} alt="" draggable={false} onError={() => setBroken(image)} />
  else if (icon) content = icon
  else if (initials)
    content = (
      <span className="nui-avatar-initials" style={{ fontSize: size * 0.4 }}>
        {initials}
      </span>
    )
  else content = <Person size={Math.round(size * 0.55)} />
  return (
    <span className="nui-avatar-face" style={face}>
      {content}
    </span>
  )
}

export function Avatar(props: AvatarProps): ReactNode {
  const { name, status, badge, onPress } = props
  const size = Math.max(0, props.size ?? 32)
  const dot = Math.max(6, size * 0.28)
  const children = (
    <>
      <AvatarFace
        name={name}
        image={props.image}
        icon={props.icon}
        color={props.color}
        textColor={props.textColor}
        size={size}
        radius={props.shape === 'rounded' ? size * 0.25 : undefined}
      />
      {badge ? (
        <span className="nui-avatar-badge">{badge}</span>
      ) : status ? (
        <span className="nui-avatar-dot" style={{ width: dot, height: dot, background: status }} />
      ) : null}
    </>
  )
  const root = rootProps('nui-avatar', props)
  const style: CSSProperties = { width: size, height: size, ...root.style }
  const label = props['aria-label'] ?? (name.trim() || undefined)
  if (onPress) {
    return (
      <button
        type="button"
        {...root}
        className={`${root.className} nui-avatar-button`}
        style={style}
        aria-label={label}
        onClick={(e) => {
          e.stopPropagation()
          onPress()
        }}
      >
        {children}
      </button>
    )
  }
  return (
    <span {...root} style={style} role="img" aria-label={label}>
      {children}
    </span>
  )
}

// ── Timestamp ────────────────────────────────────────────────────────────────

export interface TimestampProps extends PartProps {
  /** Epoch ms; null, or a moment past what a Date holds, draws nothing. */
  at: number | null
  /** A time style (relative), or your own words, redrawn on the schedule of relative. */
  format?: TimeStyle | ((at: number, now: number) => string)
  /** By default the browser's. */
  locale?: string
  /** False stops the timer (a surface out of sight). Default true. */
  active?: boolean
}

export function Timestamp(props: TimestampProps): ReactNode {
  const { at, format = 'relative', active = true } = props
  const locale = props.locale ?? globalThis.navigator?.language ?? 'en-US'
  const schedule: TimeStyle = typeof format === 'function' ? 'relative' : format
  const [tick, setTick] = useState(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: tick re-arms the timer after each redraw
  useEffect(() => {
    if (at === null || !active) return
    const delay = refreshDelay(at, schedule, Date.now())
    if (delay === null) return
    const timer = setTimeout(() => setTick((t) => t + 1), delay)
    return () => clearTimeout(timer)
  }, [at, schedule, active, tick])
  if (at === null || Number.isNaN(new Date(at).getTime())) return null
  const now = Date.now()
  const text = typeof format === 'function' ? format(at, now) : formatTime(at, format, now, locale)
  return (
    <time
      {...rootProps('nui-timestamp nui-tnum', props)}
      dateTime={new Date(at).toISOString()}
      title={fullTime(at, locale)}
    >
      {text}
    </time>
  )
}
