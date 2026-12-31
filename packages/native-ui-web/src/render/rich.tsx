/**
 * The rich content types: Markdown (the app's chat look, links sent to the
 * script, never opened), CodeView (the app's code theme, line numbers,
 * marked lines, a host-drawn diff), Avatar (initials, an image or an icon,
 * a colour picked from the name the same way on every host, a status dot)
 * and Timestamp (Intl in env.locale, redrawn as time passes).
 */

import {
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useState,
  useSyncExternalStore,
} from 'react'
import { catalog, type Json } from '../host/catalog'
import {
  common,
  dotColor,
  HUES,
  hueColor,
  hueSolid,
  hueText,
  Icon,
  mix,
  type ParentKind,
  subscribed,
  toneColor,
  useFire,
  useHost,
} from './core'
import { type CodeLine, highlightLines } from './highlight'
import { type Block, type Inline, parseMarkdown } from './markdown'
import type { NodeComponent, NodeProps } from './node'
import { formatTime, fullTime, refreshDelay, type TimeStyle } from './timefmt'

// ── Shared ───────────────────────────────────────────────────────────────────

const MAX_MARKDOWN = catalog.limits.maxMarkdownChars ?? 200_000
const MAX_CODE = catalog.limits.maxCodeChars ?? 200_000
const MAX_IMAGE = catalog.limits.maxImageBytes ?? 524_288

/** The start of `text` within `limit` characters, cut at a line end where there is one. */
function cutText(text: string, limit: number): { shown: string; cut: boolean } {
  if (text.length <= limit) return { shown: text, cut: false }
  const nl = text.lastIndexOf('\n', limit)
  let end = nl > 0 ? nl : limit
  const code = text.charCodeAt(end - 1)
  if (nl <= 0 && code >= 0xd800 && code <= 0xdbff) end--
  return { shown: text.slice(0, end), cut: true }
}

const count = (n: number) => n.toLocaleString('en-US')

function cutNote(shown: number, total: number): string {
  return `Showing the first ${count(shown)} of ${count(total)} characters`
}

/** A block that fills its column's width (a code block, a document) unless the script sizes it. */
function blockStyle(parent: ParentKind): CSSProperties {
  return parent === 'column' || parent === 'scrollV' ? { alignSelf: 'stretch', minWidth: 0 } : { minWidth: 0 }
}

/** One coloured line's content (the segments; nothing for an empty line). */
function lineContent(line: CodeLine): ReactNode {
  if (!line.segments.length) return null
  return line.segments.map((s, i) =>
    s.kind ? (
      // biome-ignore lint/suspicious/noArrayIndexKey: segments are positional and never reorder
      <span key={i} className={`nui-c-${s.kind}`}>
        {s.text}
      </span>
    ) : (
      s.text
    ),
  )
}

const DIFF_KIND: Record<string, string> = { add: 'addition', del: 'deletion', hunk: 'comment', head: 'comment' }

/**
 * `code` coloured as `language` would be in a CodeView, one React node per line (no wrapper per
 * line: the caller lays the lines out). Diff lines come back in their added, removed or hunk colour.
 */
export function renderHighlighted(code: string, language: string | null): ReactNode[] {
  return highlightLines(code, language).map((line, i) => {
    const content = lineContent(line)
    if (!line.diff || content === null) return content
    return (
      // biome-ignore lint/suspicious/noArrayIndexKey: lines are positional
      <span key={i} className={`nui-c-${DIFF_KIND[line.diff]}`}>
        {content}
      </span>
    )
  })
}

// ── Markdown ─────────────────────────────────────────────────────────────────

interface MdContext {
  /** What the address of a name begins with. */
  names: string | null
  onLink: (href: string, e: MouseEvent | null) => void
}

/** The running text at `size`, a line of it 1.5 times as tall to a whole px; headings, code and tables by as much. */
function mdSizeCss(size: number, dense: boolean): CSSProperties {
  const px = Math.min(20, Math.max(12, size))
  return { '--nui-md-k': px / (dense ? 12 : 14), lineHeight: `${Math.round(px * 1.5)}px` } as CSSProperties
}

function Markdown({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const text = p.text('text')
  const dense = p.bool('dense')
  const selectable = p.bool('selectable')
  const linkable = subscribed(p, 'link')
  const node = p.node
  const { shown, cut } = useMemo(() => cutText(text, MAX_MARKDOWN), [text])
  const blocks = useMemo(() => parseMarkdown(shown), [shown])
  const onLink = useCallback(
    (href: string, e: MouseEvent | null) => {
      if (!linkable) return
      e?.stopPropagation()
      fire(node, 'link', [href])
    },
    [fire, node, linkable],
  )
  const names = p.str('names') || null
  const ctx = useMemo<MdContext>(() => ({ onLink, names }), [onLink, names])
  const size = p.num('size')
  return (
    <div
      {...common(p, parent, dense ? 'nui-md nui-md-dense' : 'nui-md', {
        ...blockStyle(parent),
        ...(size !== null && mdSizeCss(size, dense)),
      })}
      data-selectable={selectable || undefined}
    >
      <Blocks blocks={blocks} ctx={ctx} tight={false} />
      {cut ? <p className="nui-md-note">{cutNote(shown.length, text.length)}</p> : null}
    </div>
  )
}

function Blocks({ blocks, ctx, tight }: { blocks: Block[]; ctx: MdContext; tight: boolean }): ReactNode {
  return blocks.map((b, i) => (
    // biome-ignore lint/suspicious/noArrayIndexKey: a document's blocks are positional
    <BlockView key={i} block={b} ctx={ctx} tight={tight} />
  ))
}

function BlockView({ block, ctx, tight }: { block: Block; ctx: MdContext; tight: boolean }): ReactNode {
  switch (block.type) {
    case 'heading': {
      const H = `h${block.level}` as 'h1'
      return (
        <H className="nui-md-h" data-level={block.level}>
          <Inlines items={block.children} ctx={ctx} />
        </H>
      )
    }
    case 'paragraph':
      return (
        <p className="nui-md-p" data-tight={tight || undefined}>
          <Inlines items={block.children} ctx={ctx} />
        </p>
      )
    case 'code':
      return <MdCode lang={block.lang} text={block.text} />
    case 'quote':
      return (
        <blockquote className="nui-md-quote">
          <Blocks blocks={block.children} ctx={ctx} tight={false} />
        </blockquote>
      )
    case 'list': {
      const items = block.items.map((item, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: a list's items are positional
        <li key={i} className="nui-md-li" data-task={item.checked === null ? undefined : true}>
          {item.checked === null ? null : (
            <>
              {/* The state for assistive technology; the box beside it is what shows. */}
              <input type="checkbox" className="nui-md-check-input" checked={item.checked} disabled readOnly />
              <span className="nui-md-check" aria-hidden data-checked={item.checked || undefined}>
                {item.checked ? <Icon name="check" size={10} strokeWidth={3} /> : null}
              </span>
            </>
          )}
          <Blocks blocks={item.children} ctx={ctx} tight={block.tight} />
        </li>
      ))
      if (!block.ordered) {
        return (
          <ul className="nui-md-list" data-tight={block.tight || undefined}>
            {items}
          </ul>
        )
      }
      const digits = String(block.start + block.items.length - 1).length
      return (
        <ol
          className="nui-md-list"
          data-tight={block.tight || undefined}
          start={block.start}
          style={{ paddingInlineStart: `calc(${digits}ch + 1em)` }}
        >
          {items}
        </ol>
      )
    }
    case 'table':
      return (
        <div className="nui-md-table-wrap">
          <table className="nui-md-table">
            <thead>
              <tr>
                {block.head.map((cell, i) => (
                  // biome-ignore lint/suspicious/noArrayIndexKey: columns are positional
                  <th key={i} style={block.align[i] ? { textAlign: block.align[i] ?? undefined } : undefined}>
                    <Inlines items={cell} ctx={ctx} />
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, r) => (
                // biome-ignore lint/suspicious/noArrayIndexKey: rows are positional
                <tr key={r}>
                  {row.map((cell, i) => (
                    // biome-ignore lint/suspicious/noArrayIndexKey: columns are positional
                    <td key={i} style={block.align[i] ? { textAlign: block.align[i] ?? undefined } : undefined}>
                      <Inlines items={cell} ctx={ctx} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )
    case 'rule':
      return <hr className="nui-md-hr" />
    default:
      return null
  }
}

function MdCode({ lang, text }: { lang: string | null; text: string }): ReactNode {
  const lines = useMemo(() => highlightLines(text, lang), [text, lang])
  return (
    <pre className="nui-md-pre" data-language={lang ?? undefined}>
      <code>
        {lines.map((line, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: lines are positional
          <span key={i} className="nui-md-code-line" data-diff={line.diff ?? undefined}>
            {lineContent(line)}
          </span>
        ))}
      </code>
    </pre>
  )
}

function Inlines({ items, ctx }: { items: Inline[]; ctx: MdContext }): ReactNode {
  return items.map((inl, i) => (
    // biome-ignore lint/suspicious/noArrayIndexKey: inlines are positional
    <InlineView key={i} inl={inl} ctx={ctx} />
  ))
}

/** Destinations an `<a href>` may carry (for the status bar and a11y); others stay off the element. */
const SAFE_HREF = /^(?:(?:https?|mailto|tel):|[^:]*$)/i

function InlineView({ inl, ctx }: { inl: Inline; ctx: MdContext }): ReactNode {
  switch (inl.type) {
    case 'text':
      return inl.text
    case 'code':
      return <code className="nui-md-code">{inl.text}</code>
    case 'break':
      return <br />
    case 'softbreak':
      return '\n'
    case 'em':
      return (
        <em>
          <Inlines items={inl.children} ctx={ctx} />
        </em>
      )
    case 'strong':
      return (
        <strong>
          <Inlines items={inl.children} ctx={ctx} />
        </strong>
      )
    case 'del':
      return (
        <del>
          <Inlines items={inl.children} ctx={ctx} />
        </del>
      )
    case 'link': {
      const href = inl.href
      const safe = SAFE_HREF.test(href)
      return (
        <a
          className={ctx.names && href.startsWith(ctx.names) ? 'nui-md-name' : 'nui-md-link'}
          href={safe ? href : undefined}
          title={inl.title ?? undefined}
          role={safe ? undefined : 'link'}
          tabIndex={safe ? undefined : 0}
          onClick={(e) => {
            // The host never opens a link: the script decides.
            e.preventDefault()
            ctx.onLink(href, e)
          }}
          onAuxClick={(e) => e.preventDefault()}
          onKeyDown={
            safe
              ? undefined
              : (e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault()
                    ctx.onLink(href, null)
                  }
                }
          }
        >
          <Inlines items={inl.children} ctx={ctx} />
        </a>
      )
    }
    case 'image':
      return (
        <span className="nui-md-img" title={inl.title ?? undefined}>
          {inl.alt}
        </span>
      )
    default:
      return null
  }
}

// ── CodeView ─────────────────────────────────────────────────────────────────

/** The marked lines of a `highlight` value ([12, [20, 24]]), numbered as shown, within the lines drawn. */
function markedLines(spec: Json, first: number, last: number): Set<number> {
  const out = new Set<number>()
  const entries = typeof spec === 'number' ? [spec] : Array.isArray(spec) ? spec : []
  for (const entry of entries) {
    if (typeof entry === 'number' && Number.isFinite(entry)) {
      const n = Math.trunc(entry)
      if (n >= first && n <= last) out.add(n)
    } else if (Array.isArray(entry) && entry.length === 2) {
      const [a, b] = entry
      if (typeof a !== 'number' || typeof b !== 'number' || !Number.isFinite(a) || !Number.isFinite(b)) continue
      const from = Math.max(first, Math.ceil(Math.min(a, b)))
      const to = Math.min(last, Math.floor(Math.max(a, b)))
      for (let n = from; n <= to; n++) out.add(n)
    }
  }
  return out
}

/** A tappable line: a button for the pointer and the keyboard (Enter, Space). */
function lineButton(onSelect: () => void) {
  return {
    role: 'button',
    tabIndex: 0,
    onClick: onSelect,
    onKeyDown: (e: KeyboardEvent) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault()
        onSelect()
      }
    },
  }
}

function CodeView({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const text = p.text('text')
  const language = p.str('language')
  const lineNumbers = p.bool('lineNumbers')
  const startLine = Math.trunc(p.num('startLine') ?? 1)
  const wrap = p.bool('wrap')
  const selectable = p.bool('selectable')
  const tappable = subscribed(p, 'select')
  const highlight = p.raw('highlight')
  const node = p.node
  const { shown, cut } = useMemo(() => cutText(text, MAX_CODE), [text])
  const lines = useMemo(() => {
    const body = !cut && shown.endsWith('\n') ? shown.slice(0, -1) : shown
    return highlightLines(body, language)
  }, [shown, cut, language])
  const last = startLine + lines.length - 1
  const marked = useMemo(() => markedLines(highlight, startLine, last), [highlight, startLine, last])
  const digits = Math.max(String(startLine).length, String(last).length)
  const onLine = tappable
    ? (line: number) => {
        if (selectable && (globalThis.getSelection?.()?.toString() ?? '')) return
        fire(node, 'select', [line])
      }
    : null
  return (
    <div
      {...common(p, parent, 'nui-code', blockStyle(parent))}
      data-wrap={wrap || undefined}
      data-numbers={lineNumbers || undefined}
      data-selectable={selectable || undefined}
      data-tappable={tappable || undefined}
      data-language={language ?? undefined}
    >
      <div className="nui-code-scroll">
        <div className="nui-code-lines" style={{ '--nui-code-digits': digits } as CSSProperties}>
          {lines.map((line, i) => {
            const n = startLine + i
            return (
              <div
                // biome-ignore lint/suspicious/noArrayIndexKey: lines are positional
                key={i}
                className="nui-code-line"
                data-line={n}
                data-mark={marked.has(n) || undefined}
                data-diff={line.diff ?? undefined}
                {...(onLine ? lineButton(() => onLine(n)) : null)}
              >
                <span className="nui-code-gutter" aria-hidden>
                  {lineNumbers ? n : null}
                </span>
                <span className="nui-code-text">{lineContent(line)}</span>
              </div>
            )
          })}
        </div>
      </div>
      {cut ? <div className="nui-code-note">{cutNote(shown.length, text.length)}</div> : null}
    </div>
  )
}

// ── Avatar ───────────────────────────────────────────────────────────────────

const IMAGE_URI = /^data:image\/(?:png|jpeg|webp);base64,([A-Za-z0-9+/]*={0,2})$/

/** A data URI an Avatar draws (png, jpeg, webp, at most limits.maxImageBytes decoded), else null. */
export function avatarImage(src: string | null): string | null {
  if (!src) return null
  const m = IMAGE_URI.exec(src)
  if (!m?.[1]) return null
  const b64 = m[1]
  const pad = b64.endsWith('==') ? 2 : b64.endsWith('=') ? 1 : 0
  const bytes = Math.floor((b64.length * 3) / 4) - pad
  return bytes <= MAX_IMAGE ? src : null
}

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

/** What an Avatar shows inside its shape: an image, an icon, or the initials, in the hue given or the name's own. */
export function AvatarFace({
  name,
  icon,
  hue: given,
  image: file,
  size,
  radius = size / 2,
  solid = false,
}: {
  name: string
  icon?: string | null
  hue?: string | null
  image?: string | null
  size: number
  radius?: number
  /** Filled with the whole hue. */
  solid?: boolean
}): ReactNode {
  const src = avatarImage(file ?? null)
  const [broken, setBroken] = useState<string | null>(null)
  const image = src && src !== broken ? src : null
  const hue = given && given !== 'none' ? given : hueOfName(name)
  const initials = initialsOf(name)
  const tint = hueColor(hue)
  const whole = solid ? hueSolid(hue) : null
  const face: CSSProperties = whole
    ? { background: whole, color: 'var(--nui-on-solid)', borderRadius: radius }
    : tint
      ? { background: mix(tint, 16), color: hueText(hue) ?? tint, borderRadius: radius }
      : { background: 'var(--nui-elevated)', color: 'var(--nui-muted)', borderRadius: radius }
  let content: ReactNode
  if (image)
    content = <img className="nui-avatar-img" src={image} alt="" draggable={false} onError={() => setBroken(src)} />
  else if (icon) content = <Icon name={icon} size={Math.round(size * 0.55)} />
  else if (initials)
    content = (
      <span className="nui-avatar-initials" style={{ fontSize: size * 0.4 }}>
        {initials}
      </span>
    )
  else content = <Icon name="user" size={Math.round(size * 0.55)} color="var(--nui-muted)" />
  return (
    <span className="nui-avatar-face" style={face}>
      {content}
    </span>
  )
}

function Avatar({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const name = p.text('name')
  const size = Math.max(0, p.num('size') ?? 32)
  const status = p.en('status')
  const pressable = subscribed(p, 'press')
  const dot = Math.max(6, size * 0.28)
  const children = (
    <>
      <AvatarFace
        name={name}
        icon={p.str('icon')}
        hue={p.en('hue')}
        image={p.str('image')}
        size={size}
        radius={p.en('shape') === 'rounded' ? size * 0.25 : undefined}
        solid={p.bool('solid')}
      />
      {status ? (
        <span className="nui-avatar-dot" style={{ width: dot, height: dot, background: dotColor(status) }} />
      ) : null}
    </>
  )
  const attrs = common(p, parent, 'nui-avatar', { width: size, height: size })
  const label = attrs['aria-label'] ?? (name.trim() || undefined)
  if (pressable) {
    return (
      <button
        type="button"
        {...attrs}
        className="nui-avatar nui-avatar-button"
        aria-label={label}
        onClick={(e) => {
          e.stopPropagation()
          fire(p.node, 'press')
        }}
      >
        {children}
      </button>
    )
  }
  return (
    <span {...attrs} role="img" aria-label={label}>
      {children}
    </span>
  )
}

// ── Timestamp ────────────────────────────────────────────────────────────────

function Timestamp({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const env = useSyncExternalStore(host.subscribe, host.getState, host.getState).env
  const at = p.num('at')
  const style = (p.en('style') ?? 'relative') as TimeStyle
  const role = p.en('role') ?? 'body'
  const tone = p.en('tone')
  const visible = env.visible
  const [tick, setTick] = useState(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: tick re-arms the timer after each redraw
  useEffect(() => {
    if (at === null || !visible) return
    const delay = refreshDelay(at, style, host.clock())
    if (delay === null) return
    const timer = setTimeout(() => setTick((t) => t + 1), delay)
    return () => clearTimeout(timer)
  }, [at, style, visible, tick, host])
  // null, or a moment past what a Date holds: nothing.
  if (at === null || Number.isNaN(new Date(at).getTime())) return null
  const text = formatTime(at, style, host.clock(), env.locale)
  const full = fullTime(at, env.locale)
  const attrs = common(p, parent, `nui-timestamp nui-t-${role} nui-tnum`, { color: toneColor(tone) })
  return (
    <time {...attrs} dateTime={new Date(at).toISOString()} title={full}>
      {text}
    </time>
  )
}

export const RICH_COMPONENTS: Record<string, NodeComponent> = {
  Markdown,
  CodeView,
  Avatar,
  Timestamp,
}
