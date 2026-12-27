/**
 * HeatGrid (catalogue 5): rows by columns of small cells, with their labels, that scroll sideways when they don't fit;
 * and catalogue 8's small form (`cell`): no labels, a pulse of many weeks, the last of them when there is no room for all.
 */

import {
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  useContext,
  useEffect,
  useRef,
  useState,
} from 'react'
import { catalog } from '../host/catalog'
import { common, hueColor, ItemContext, subscribed, useFire } from './core'
import { useBox } from './files'
import { useTextWidth } from './measure'
import type { NodeComponent, NodeProps } from './node'
import { isTap, Readout, say, toneOf, useReadout } from './parts'

interface Cell {
  r: number
  c: number
  dots?: string[]
  level?: number
  tone?: string
  label?: string
  dim?: boolean
  ahead?: boolean
}

const EVERY = [1, 2, 3, 4, 6, 8, 12]
const at = (v: unknown): v is number => Number.isInteger(v) && (v as number) >= 0

/** What a cell is filled and outlined with. */
function cellStyle(cell: Cell | null, small: boolean, color: string): React.CSSProperties {
  const empty = small ? 'var(--nui-elevated)' : 'var(--nui-ground)'
  const outline = small ? undefined : 'inset 0 0 0 1px var(--nui-hairline)'
  if (cell?.ahead) return {}
  if (!cell) return { background: small ? empty : undefined, boxShadow: outline }
  const level = typeof cell.level === 'number' ? Math.min(1, Math.max(0, cell.level)) : null
  const tone = toneOf(cell.tone)
  const base =
    level !== null
      ? `color-mix(in srgb, ${color} ${Number((level * 100).toFixed(2))}%, ${empty})`
      : cell.dots?.length && !tone
        ? 'var(--nui-elevated)'
        : small
          ? empty
          : 'transparent'
  return {
    background: tone ? `linear-gradient(color-mix(in srgb, ${tone} 14%, transparent) 0 0), ${base}` : base,
    boxShadow: tone
      ? `inset 0 0 0 1px color-mix(in srgb, ${tone} 55%, transparent)`
      : level !== null
        ? small
          ? undefined
          : `inset 0 0 0 1px color-mix(in srgb, var(--nui-hairline) ${Math.round((1 - level) * 100)}%, transparent)`
        : cell.dots?.length
          ? undefined
          : outline,
    opacity: cell.dim ? 0.45 : undefined,
  }
}

function Dots({ dots }: { dots: string[] }): ReactNode {
  const many = dots.length > 4
  const shown = many ? dots.slice(0, 3) : dots
  return (
    <span className="nui-heat-dots" data-two={dots.length > 2 || undefined}>
      {shown.map((hue, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: dots are positional
        <span key={i} className="nui-dot6" style={{ background: hueColor(hue) ?? 'var(--nui-muted)' }} />
      ))}
      {many ? <span className="nui-heat-plus" /> : null}
    </span>
  )
}

function HeatGrid({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const measure = useTextWidth()
  const inRow = useContext(ItemContext) !== null
  const [el, setEl] = useState<HTMLElement | null>(null)
  const [boxW, boxH] = useBox(el)
  const scroller = useRef<HTMLDivElement | null>(null)
  const [focus, setFocus] = useState<number | null>(null)

  const columns = p.strs('columns') ?? []
  const names = p.strs('rows') ?? []
  const rows = names.slice(0, Math.floor(catalog.limits.maxHeatCells / Math.max(1, columns.length)))
  const cells = new Map<number, Cell>()
  const raw = p.raw('cells')
  for (const e of (Array.isArray(raw) ? raw : []) as unknown as Cell[])
    if (e && at(e.r) && at(e.c) && e.r < rows.length && e.c < columns.length) cells.set(e.r * columns.length + e.c, e)
  const picked = p.raw('selected')
  const selected =
    Array.isArray(picked) && at(picked[0]) && at(picked[1]) && picked[0] < rows.length && picked[1] < columns.length
      ? picked[0] * columns.length + picked[1]
      : -1
  const live = subscribed(p, 'select') && !inRow
  const least = p.num('cell')
  const small = least !== null
  const width = boxW || 320
  const color = p.bool('ink') ? 'var(--nui-text)' : (hueColor(p.en('hue')) ?? 'var(--nui-text-secondary)')

  // Where the cells stand: `from` the first column drawn, `w` and `h` a cell's, `step`s from one to the next.
  const gap = small ? 4 : 3
  const between = (n: number) => Math.max(0, n - 1) * gap
  let labels = 0
  let head = 0
  let from = 0
  let w: number
  let h: number
  let own: number
  let every = 1
  const details = p.strs('details')
  if (small) {
    const side = Math.max(10, least)
    const n = Math.min(columns.length, Math.max(1, Math.floor((width + gap) / (side + gap))))
    from = columns.length - n
    const share = n ? (width - between(n)) / n : 0
    const square = Math.min(share, 2 * side)
    own = rows.length * square + between(rows.length)
    const given = p.num('height')
    // A height it was given by what holds it, more than its squares take or less, is shared as its own is.
    const tall = given !== null && given > 0 ? given : boxH && Math.abs(boxH - own) > 0.5 ? boxH : null
    w = tall === null ? square : share
    h = tall === null ? square : Math.max(1, (tall - between(rows.length)) / Math.max(1, rows.length))
    if (given !== null && given > 0) own = given
  } else {
    const widest = Math.max(
      0,
      ...rows.map((r) => measure(r, 'smallStrong')),
      ...rows.map((_, i) => measure(details?.[i] ?? '', 'small')),
    )
    labels = widest ? Math.min(widest + 11, width * 0.4) : 0
    const window = width - labels
    w = Math.max(32, (window - between(columns.length)) / Math.max(1, columns.length))
    const wide = columns.map((c) => measure(c, 'codeSmall'))
    every = EVERY.find((k) => wide.every((label, i) => i % k !== 0 || label <= k * w + (k - 1) * gap - 12)) ?? 12
    head = rows.length && columns.some(Boolean) ? 20 : 0
    const least = Math.max(live ? 44 : 28, details?.some(Boolean) ? 32 : 16)
    own = head + rows.length * least + between(rows.length)
    h = Math.max(least, (Math.max(boxH, own) - head - between(rows.length)) / Math.max(1, rows.length))
  }
  const [stepX, stepY] = [w + gap, h + gap]
  const shown = columns.length - from
  const across = shown * w + between(shown)

  const said = (i: number) => {
    const cell = cells.get(i)
    const count = cell?.dots?.length ?? 0
    const what =
      cell?.label ??
      (count
        ? `${count} ${count === 1 ? 'dot' : 'dots'}`
        : typeof cell?.level === 'number'
          ? `${Math.round(Math.min(1, Math.max(0, cell.level)) * 100)}%`
          : 'empty')
    const r = Math.floor(i / columns.length)
    return say(rows[r], columns[i % columns.length], what)
  }
  const under = (e: MouseEvent | PointerEvent): number | null => {
    const box = (e.currentTarget as HTMLElement).getBoundingClientRect()
    const x = e.clientX - box.left - labels + (scroller.current?.scrollLeft ?? 0)
    const y = e.clientY - box.top - head
    if (x < -24 || y < -24 || x > across + 24 || y > rows.length * stepY + 24 || !shown || !rows.length) return null
    const c = Math.min(shown - 1, Math.max(0, Math.floor(x / stepX))) + from
    return Math.min(rows.length - 1, Math.max(0, Math.floor(y / stepY))) * columns.length + c
  }
  const { held, handlers } = useReadout((e) => {
    const i = under(e)
    return i === null ? null : said(i)
  })
  const send = (i: number | null) =>
    i !== null && i >= 0 && fire(p.node, 'select', [Math.floor(i / columns.length), i % columns.length])
  const onKeyDown = (e: KeyboardEvent) => {
    const now = focus ?? Math.max(selected, from)
    const [r, c] = [Math.floor(now / columns.length), now % columns.length]
    const to = {
      ArrowRight: c < columns.length - 1 ? now + 1 : now,
      ArrowLeft: c > from ? now - 1 : now,
      ArrowDown: r < rows.length - 1 ? now + columns.length : now,
      ArrowUp: r > 0 ? now - columns.length : now,
      Home: r * columns.length + from,
      End: (r + 1) * columns.length - 1,
    }[e.key]
    if (isTap(e)) send(now)
    else if (to !== undefined) setFocus(to)
    else return
    e.preventDefault()
    e.stopPropagation()
  }
  // The picked one in view, at first and when it changes.
  const seen = focus ?? selected
  useEffect(() => {
    const box = scroller.current
    if (small || !box || seen < 0) return
    const left = (seen % Math.max(1, columns.length)) * stepX
    if (left < box.scrollLeft) box.scrollLeft = left
    else if (left + w > box.scrollLeft + box.clientWidth) box.scrollLeft = left + w - box.clientWidth
  }, [seen, small, stepX, w, columns.length])

  const attrs = common(p, parent, small ? 'nui-heat nui-heat-small' : 'nui-heat')
  const corner = small ? 3 : 6
  const more = names.length - rows.length
  return (
    // biome-ignore lint/a11y/useSemanticElements: a group of cells, not of a form's fields
    <div
      ref={setEl}
      {...attrs}
      style={{ ...attrs.style, minHeight: small ? 0 : own }}
      role="group"
      aria-label={attrs['aria-label']}
      data-select={live || undefined}
      tabIndex={live && rows.length && columns.length ? 0 : undefined}
      onClick={
        live
          ? (e) => {
              e.stopPropagation()
              send(under(e))
            }
          : undefined
      }
      onKeyDown={live ? onKeyDown : undefined}
      onFocus={live ? () => setFocus(Math.max(selected, from)) : undefined}
      onBlur={live ? () => setFocus(null) : undefined}
      {...handlers}
    >
      {/* As tall as its squares where nothing says how tall it is, and no obstacle where something does. */}
      {small ? <div style={{ height: own }} /> : null}
      {small
        ? null
        : rows.map((name, r) => (
            <span
              // biome-ignore lint/suspicious/noArrayIndexKey: rows are positional
              key={r}
              className="nui-heat-name"
              style={{ top: head + r * stepY, height: h, width: Math.max(0, labels - 10) }}
            >
              <span className="nui-t-smallStrong">{name}</span>
              {details?.[r] ? <span className="nui-t-small nui-heat-detail">{details[r]}</span> : null}
            </span>
          ))}
      <div className="nui-heat-window" ref={scroller} style={{ left: labels, overflowX: small ? undefined : 'auto' }}>
        <div
          className="nui-heat-cells"
          style={{ width: across, height: head + rows.length * h + between(rows.length) }}
        >
          {head
            ? columns.map((name, c) => {
                if (c % every || !name) return null
                const wide = measure(name, 'codeSmall') + 1
                const left = Math.max(0, Math.min(c * stepX + (w - wide) / 2, across - wide))
                return (
                  // biome-ignore lint/suspicious/noArrayIndexKey: columns are positional
                  <span key={c} className="nui-t-codeSmall nui-heat-head" style={{ left }}>
                    {name}
                  </span>
                )
              })
            : null}
          {rows.map((_, r) =>
            Array.from({ length: shown }, (_, k) => {
              const i = r * columns.length + k + from
              const cell = cells.get(i) ?? null
              return (
                <span
                  key={i}
                  className="nui-heat-cell"
                  role="img"
                  aria-label={said(i)}
                  data-cell={`${r} ${k + from}`}
                  data-ahead={cell?.ahead || undefined}
                  data-selected={i === selected || undefined}
                  data-focus={i === focus || undefined}
                  style={{
                    ...{ left: k * stepX, top: head + r * stepY, width: w, height: h, borderRadius: corner },
                    ...cellStyle(cell, small, color),
                  }}
                >
                  {cell?.ahead ? (
                    <svg width="100%" height="100%" aria-hidden="true">
                      <rect x={0.5} y={0.5} width={Math.max(0, w - 1)} height={Math.max(0, h - 1)} rx={corner - 0.5} />
                    </svg>
                  ) : null}
                  {!small && cell?.dots?.length ? <Dots dots={cell.dots} /> : null}
                </span>
              )
            }),
          )}
        </div>
      </div>
      {more > 0 ? <span className="nui-t-small nui-heat-more">{more} more</span> : null}
      <Readout held={held} width={width} />
    </div>
  )
}

export const HEAT_COMPONENTS: Record<string, NodeComponent> = { HeatGrid }
