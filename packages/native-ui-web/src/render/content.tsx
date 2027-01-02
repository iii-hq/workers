/**
 * Content (design §6.3): Text, Icon, Badge, StatusDot, Spinner, Progress, EmptyState, Image, StatusPanel,
 * in the app's look (Content.kt and components/Basics.kt of the Android host).
 */

import { LINES } from '@iii-dev/native-ui/surface'
import { type CSSProperties, type ReactNode, useEffect } from 'react'
import { catalog } from '../host/catalog'
import { isFile } from '../host/files'
import {
  badgeColor,
  common,
  dotColor,
  hueColor,
  hueSolid,
  hueText,
  Icon,
  mix,
  subscribed,
  toneColor,
  useFire,
  useHost,
  usePress,
} from './core'
import { Failure, useImage } from './files'
import { Children, type NodeComponent, type NodeProps } from './node'

/** The size of each role's letters (tokens.css), to which Text.size keeps the line of its own. */
const SIZES: Record<string, number> = {
  ...{ body: 14, strong: 14, large: 16, small: 12, smallStrong: 12, micro: 11, heading: 16, title: 18, display: 28 },
  ...{ code: 12, codeSmall: 11, id: 12, idSmall: 11 },
}

/** Text.size (catalogue 6): the role's face and weight, larger; from 32 up the lines and the letters are closer. */
function sizeCss(size: number, role: string): CSSProperties {
  const px = Math.min(120, Math.max(10, size))
  if (px >= 32) return { fontSize: px, lineHeight: 1.1, letterSpacing: '-0.02em' }
  const lines = LINES as Record<string, number>
  return { fontSize: px, lineHeight: (lines[role] ?? lines.body) / (SIZES[role] ?? SIZES.body) }
}

/** enums.textWeight. */
export const WEIGHTS: Record<string, number> = { regular: 400, medium: 500, semibold: 600 }

/** Text roles whose class is `nui-t-<role>`. */
const ROLES = new Set(catalog.enums.textRole)

export function roleClass(role: string | null): string {
  return `nui-t-${role && ROLES.has(role) ? role : 'body'}`
}

/** A one-line text cut in the middle (a path, an address): the start ellipsized, the last characters kept. */
function MiddleCut({ text }: { text: string }): ReactNode {
  const keep = Math.min(12, Math.floor(text.length / 2))
  if (keep < 2) return text
  return (
    <span className="nui-middle" title={text}>
      <span className="nui-middle-start">{text.slice(0, text.length - keep)}</span>
      <span className="nui-middle-end">{text.slice(text.length - keep)}</span>
    </span>
  )
}

function Text({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const node = p.node
  const press = subscribed(p, 'press') ? () => fire(node, 'press') : null
  const long = subscribed(p, 'longPress') ? () => fire(node, 'longPress') : null
  const handlers = usePress(press, long, { role: press ? 'button' : undefined })
  const role = p.en('role') ?? 'body'
  const tone = p.en('tone') ?? 'default'
  const text = p.text('text')
  let maxLines = p.num('maxLines') ?? 0
  let overflow = p.en('overflow') ?? 'end'
  // The micro label is one line, uppercase, faint unless a tone says otherwise (the app's MicroLabel).
  if (role === 'micro') maxLines = 1
  if (overflow === 'middle') {
    if (maxLines <= 0) maxLines = 1
    else if (maxLines > 1) overflow = 'end'
  }
  const style: CSSProperties = {
    color: role === 'micro' && tone === 'default' ? 'var(--nui-faint)' : toneColor(tone),
    textAlign: (p.en('align') ?? 'start') as CSSProperties['textAlign'],
  }
  const size = p.num('size')
  if (size !== null) Object.assign(style, sizeCss(size, role))
  const weight = p.en('fontWeight')
  if (weight) style.fontWeight = WEIGHTS[weight]
  let cls = `nui-text ${roleClass(role)}`
  if (maxLines === 1) cls += overflow === 'clip' ? ' nui-one-line nui-clip' : ' nui-one-line'
  else if (maxLines > 1) {
    cls += ' nui-clamp'
    style.WebkitLineClamp = maxLines
  }
  if (p.bool('selectable')) cls += ' nui-selectable'
  if (press || long) cls += ' nui-pressable'
  const attrs = common(p, parent, cls, style)
  return (
    <div {...attrs} {...handlers}>
      {maxLines === 1 && overflow === 'middle' ? <MiddleCut text={text} /> : text}
    </div>
  )
}

function IconNode({ p, parent }: NodeProps): ReactNode {
  const size = p.num('size') ?? 16
  const color = hueColor(p.en('hue')) ?? toneColor(p.en('tone') ?? 'muted')
  return (
    <span {...common(p, parent, 'nui-icon-node nui-natural', { width: size, height: size })}>
      <Icon name={p.str('name') || 'square'} size={size} color={color} />
    </span>
  )
}

/** A pill (Basics.kt Pill): the colour at 10 % (8 % for muted), its edge at 15 %, SmallMedium. */
export function Pill({
  text,
  color,
  icon,
  className,
  style,
}: {
  text: string
  color: string
  icon?: string | null
  className?: string
  style?: CSSProperties
}): ReactNode {
  return (
    <span
      className={className ? `nui-pill ${className}` : 'nui-pill'}
      style={{
        color,
        background: mix(color, color === 'var(--nui-muted)' ? 8 : 10),
        borderColor: mix(color, 15),
        ...style,
      }}
    >
      {icon ? <Icon name={icon} size={12} color={color} /> : null}
      <span className="nui-t-smallStrong nui-one-line">{text}</span>
    </span>
  )
}

function Badge({ p, parent }: NodeProps): ReactNode {
  const hue = p.en('hue')
  const color = hueText(hue) ?? badgeColor(p.en('variant'))
  const attrs = common(p, parent, 'nui-natural nui-badge')
  const solid = p.bool('solid') ? hueSolid(hue) : null
  if (solid) {
    const icon = p.str('icon')
    return (
      <span {...attrs}>
        <span className="nui-badge-solid" style={{ background: solid }}>
          {icon ? <Icon name={icon} size={12} color="var(--nui-on-solid)" /> : null}
          <span className="nui-one-line">{p.text('text')}</span>
        </span>
      </span>
    )
  }
  return (
    <span {...attrs} style={attrs.style}>
      <Pill
        text={p.text('text')}
        color={color}
        icon={p.str('icon')}
        style={hueColor(hue) ? { background: mix(hueColor(hue) as string, 10) } : undefined}
      />
    </span>
  )
}

function StatusDot({ p, parent }: NodeProps): ReactNode {
  const size = p.num('size') ?? 8
  const color = hueColor(p.en('hue')) ?? dotColor(p.en('tone'))
  return (
    <span
      {...common(p, parent, p.bool('pulse') ? 'nui-dot nui-natural nui-pulse' : 'nui-dot nui-natural', {
        width: size,
        height: size,
        background: color,
      })}
      role="img"
      aria-label={p.str('a11yLabel') ?? undefined}
    />
  )
}

/** The app's spinner: a ring at 25 % and a 270° arc going round. */
export function Spinner({ size = 16, color = 'var(--nui-text)' }: { size?: number; color?: string }): ReactNode {
  return (
    <span
      className="nui-spinner"
      style={{ width: size, height: size, color, borderWidth: size <= 14 ? 1.5 : 2 }}
      role="progressbar"
      aria-label="Loading"
    />
  )
}

function SpinnerNode({ p, parent }: NodeProps): ReactNode {
  const size = p.num('size') ?? 16
  const color = toneColor(p.en('tone'))
  const attrs = common(p, parent, 'nui-spinner nui-natural', {
    width: size,
    height: size,
    color,
    borderWidth: size <= 14 ? 1.5 : 2,
  })
  return <span {...attrs} role="progressbar" aria-label={attrs['aria-label'] ?? 'Loading'} />
}

function Progress({ p, parent }: NodeProps): ReactNode {
  const value = p.num('value')
  const color = toneColor(p.en('tone'))
  const attrs = common(p, parent, value === null ? 'nui-progress nui-indeterminate' : 'nui-progress')
  const v = value === null ? null : Math.min(1, Math.max(0, value))
  return (
    <div
      {...attrs}
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={v === null ? undefined : Math.round(v * 100)}
    >
      <span className="nui-progress-bar" style={{ background: color, width: v === null ? undefined : `${v * 100}%` }} />
    </div>
  )
}

function EmptyState({ p, parent }: NodeProps): ReactNode {
  const description = p.str('description')
  const actions = p.node.slots.get(0)?.length ?? 0
  return (
    <div {...common(p, parent, 'nui-empty')}>
      <div className="nui-empty-icon">
        <Icon name={p.str('icon') || 'info'} size={22} color="var(--nui-muted)" />
      </div>
      <div className="nui-t-title nui-empty-title">{p.text('title')}</div>
      {description ? <div className="nui-t-body nui-empty-body">{description}</div> : null}
      {actions ? (
        <div className="nui-empty-actions">
          <Children node={p.node} slot={0} parent="row" />
        </div>
      ) : null}
    </div>
  )
}

const DATA_URI = /^data:image\/(png|jpeg|webp);base64,([A-Za-z0-9+/=\s]*)$/

function Image({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const fire = useFire()
  const node = p.node
  const src = p.text('src')
  const file = p.raw('file')
  const { value, stale, error, retry } = useImage(file)
  useEffect(() => {
    if (error) fire(node, 'error', [`${error.code}: ${error.message}`])
  }, [error, fire, node])
  const radius = p.num('radius') ?? 0
  const cover = p.en('fit') === 'cover'
  const attrs = common(p, parent, 'nui-image nui-natural', {
    borderRadius: radius || undefined,
    objectFit: cover ? 'cover' : 'contain',
    objectPosition: cover && p.en('anchor') === 'top' ? 'top' : undefined,
  })
  let ok = false
  if (src) {
    const m = DATA_URI.exec(src)
    if (!m) host.logOnce('image:src', 'Image: only data:image/png|jpeg|webp;base64 URIs are drawn (no URLs)')
    else if (Math.floor((m[2].replace(/\s/g, '').length * 3) / 4) > catalog.limits.maxImageBytes) {
      host.logOnce('image:size', `Image: more than ${catalog.limits.maxImageBytes} bytes`)
    } else ok = true
  }
  // The worker's file; src until it is there or when it can't be had; else the picture before, or the room it takes.
  const shown = ok && stale ? src : (value ?? (ok ? src : null))
  if (shown) return <img {...attrs} src={shown} alt={attrs['aria-label'] ?? ''} draggable={false} />
  if (!isFile(file)) return <span {...attrs} />
  const aspect = p.num('aspect')
  if (aspect && aspect > 0) attrs.style.aspectRatio = `${aspect}`
  return (
    <span {...attrs} data-waits={!error || undefined}>
      {error ? <Failure code={error.code} retry={retry} /> : null}
    </span>
  )
}

const STATUS: Record<string, { tint: string; text: string; icon: string }> = {
  info: { tint: 'var(--nui-blue)', text: 'var(--nui-blue)', icon: 'info' },
  success: { tint: 'var(--nui-success)', text: 'var(--nui-success-text)', icon: 'circle-check' },
  warn: { tint: 'var(--nui-warning)', text: 'var(--nui-warning)', icon: 'triangle-alert' },
  alert: { tint: 'var(--nui-destructive)', text: 'var(--nui-destructive-text)', icon: 'circle-alert' },
}

function StatusPanel({ p, parent }: NodeProps): ReactNode {
  const s = STATUS[p.en('variant') ?? 'info'] ?? STATUS.info
  const detail = p.str('detail')
  const hasAction = (p.node.slots.get(0)?.length ?? 0) > 0
  return (
    <div
      {...common(p, parent, 'nui-status-panel', { background: mix(s.tint, 8), borderColor: mix(s.tint, 25) })}
      role="status"
    >
      <Icon name={p.str('icon') || s.icon} size={16} color={s.text} />
      <div className="nui-status-panel-text">
        <div className="nui-t-strong nui-clamp" style={{ WebkitLineClamp: 3, color: 'var(--nui-text)' }}>
          {p.text('headline')}
        </div>
        {detail ? (
          <div className="nui-t-small nui-clamp" style={{ WebkitLineClamp: 6, color: 'var(--nui-text-secondary)' }}>
            {detail}
          </div>
        ) : null}
      </div>
      {hasAction ? <Children node={p.node} slot={0} parent="row" /> : null}
    </div>
  )
}

export const CONTENT_COMPONENTS: Record<string, NodeComponent> = {
  Text,
  Icon: IconNode,
  Badge,
  StatusDot,
  Spinner: SpinnerNode,
  Progress,
  EmptyState,
  Image,
  StatusPanel,
}
