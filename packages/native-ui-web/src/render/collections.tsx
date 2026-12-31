/**
 * Collections (design §6.5): the templated List, ListRow, Card and Lanes.
 *
 * A List draws each item with its template (slot 1 + the item's kind) inside an ItemContext, so the template's
 * `$item` bindings read that item and its events go out as item events. It scrolls by itself (drawn whole inside
 * another vertical scroller), sends `endReached` / `startReached` once per item count as its last / first five
 * items come into view, keeps the end in view with `anchor: bottom`, and, with a `dragGroup`, lets its rows be
 * dragged (the browser's drag and drop) onto any List of the same group, which hears `drop [key, index, source]`.
 * In a Widget with `fit` (catalogue 4) it does not scroll: it draws the rows that fit in its box, then one
 * "+N more" line.
 */

import {
  type CSSProperties,
  type DragEvent,
  memo,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { type Json, propByName, typeTag } from '../host/catalog'
import type { WebHost } from '../host/host'
import type { HostNode, JsonObjectItem } from '../host/tree'
import { itemPath } from '../host/tree'
import { WEIGHTS } from './content'
import {
  common,
  hueColor,
  Icon,
  InVerticalScrollContext,
  InWidgetContext,
  ItemContext,
  type ItemScope,
  mix,
  ParentContext,
  paddingCss,
  paddingIsZero,
  subscribed,
  toneColor,
  useFire,
  useHost,
  usePress,
  WideContext,
} from './core'
import { RefreshRow, usePullToRefresh } from './layout'
import { Children, type NodeComponent, type NodeProps, NodeView } from './node'
import { hueOf, PartBlockBox, toneOf } from './parts'
import { clockText } from './timefmt'

// ── List ─────────────────────────────────────────────────────────────────────

/** Rows drawn at first; more as the person scrolls toward the end (the start, anchored at the bottom). */
const WINDOW = 200

interface Drag {
  host: WebHost
  group: string
  list: number
  key: Json
  index: number
}

/** The row being dragged (one at a time, page-wide). */
let dragging: Drag | null = null

function keyOf(item: JsonObjectItem, field: string): Json {
  const v = itemPath(item, field)
  return v === undefined ? null : v
}

const ListItemRow = memo(function ListItemRow({
  listId,
  item,
  itemKey,
  index,
  template,
  divider,
  draggable,
  onDragStart,
  onDragEnd,
}: {
  listId: number
  item: JsonObjectItem
  itemKey: Json
  index: number
  template: number | undefined
  divider: boolean
  draggable: boolean
  onDragStart?: (e: DragEvent, key: Json, index: number) => void
  onDragEnd?: () => void
}): ReactNode {
  const scope = useMemo<ItemScope>(() => ({ listId, key: itemKey, item }), [listId, itemKey, item])
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: a row a mouse can drag to another List (dragGroup)
    <div
      className="nui-list-item"
      data-row-index={index}
      draggable={draggable || undefined}
      onDragStart={draggable && onDragStart ? (e) => onDragStart(e, itemKey, index) : undefined}
      onDragEnd={draggable ? onDragEnd : undefined}
    >
      {divider ? <hr className="nui-divider" /> : null}
      {template !== undefined ? (
        <ItemContext.Provider value={scope}>
          <ParentContext.Provider value="column">
            <NodeView id={template} />
          </ParentContext.Provider>
        </ItemContext.Provider>
      ) : null}
    </div>
  )
})

/** The "+N more" line of a List with fit, and the space it takes (with the List's gap). */
const MORE_LINE = 18

/**
 * A List with fit: how many rows fit. It measures with every row drawn (before the paint), then draws that many;
 * again when the items or the box change.
 */
function useFit(el: HTMLElement | null, fit: boolean, items: Json[], gap: number): number | null {
  const [box, setBox] = useState('')
  const [cut, setCut] = useState<{ items: Json[]; box: string; n: number } | null>(null)
  useEffect(() => {
    if (!el || !fit || typeof ResizeObserver === 'undefined') return
    const body = el.closest('.nui-widget-body')
    const read = () => setBox(`${el.clientHeight}:${body?.clientHeight ?? 0}`)
    const ro = new ResizeObserver(read)
    ro.observe(el)
    if (body) ro.observe(body)
    read()
    return () => ro.disconnect()
  }, [el, fit])
  const current = fit && cut !== null && cut.items === items && cut.box === box
  useLayoutEffect(() => {
    if (!fit || !el || current) return
    const content = el.firstElementChild
    if (!content) return
    const body = el.closest('.nui-widget-body')
    const limit = Math.min(
      el.getBoundingClientRect().bottom,
      body?.getBoundingClientRect().bottom ?? Number.POSITIVE_INFINITY,
    )
    const rows = [...content.querySelectorAll<HTMLElement>(':scope > [data-row-index]')]
    const bottom = (r: HTMLElement) => r.getBoundingClientRect().bottom
    let n = rows.length
    if (rows.length && bottom(rows[rows.length - 1]) > limit + 0.5) {
      const room = limit - MORE_LINE - gap
      n = 0
      while (n < rows.length && bottom(rows[n]) <= room + 0.5) n++
    }
    setCut({ items, box, n })
  }, [fit, el, current, items, box, gap])
  return current ? (cut?.n ?? null) : null
}

function List({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const node = p.node
  const id = node.id
  const fit = useContext(InWidgetContext) && p.bool('fit')
  // Inside a vertical scroller it is drawn whole, not as a scroller of its own.
  const nested = useContext(InVerticalScrollContext) && !fit
  const items = node.items ?? []
  const keyField = p.str('keyField') || 'key'
  const kindField = p.str('kindField')
  const dividers = p.bool('dividers')
  const gap = p.num('gap') || undefined
  const pad = paddingCss(p.raw('contentPadding'))
  // A List with fit neither scrolls nor anchors.
  const anchorBottom = p.en('anchor') === 'bottom' && !fit
  const group = p.str('dragGroup')
  const templates = [1, 2, 3, 4].map((slot) => node.slots.get(slot)?.[0])
  const [el, setEl] = useState<HTMLDivElement | null>(null)
  const [limit, setLimit] = useState(WINDOW)
  const [dropAt, setDropAt] = useState<number | null>(null)
  const fits = useFit(el, fit, items, gap ?? 0)
  const refreshes = !nested && !fit && subscribed(p, 'refresh')
  usePullToRefresh(el, refreshes, () => {
    host.setLocal(id, 'refreshing', true)
    host.emit(id, 'refresh')
  })

  // The rows drawn: a window of the items, from the start (or from the end, anchored at the bottom); with fit,
  // the ones that fit.
  const from = anchorBottom ? Math.max(0, items.length - limit) : 0
  const to = fits !== null ? Math.min(items.length, fits) : anchorBottom ? items.length : Math.min(items.length, limit)

  // endReached / startReached: the last (first) five items in view, once per item count; and the window grows.
  const endAt = useRef(-1)
  const startAt = useRef(-1)
  const endSub = subscribed(p, 'endReached')
  const startSub = subscribed(p, 'startReached')
  useEffect(() => {
    if (!el || typeof IntersectionObserver === 'undefined') return
    const root = nested ? null : el
    const count = items.length
    const watch: [Element, () => void][] = []
    const row = (i: number) => el.querySelector(`:scope > .nui-list-content > [data-row-index="${i}"]`)
    const last = row(Math.max(from, count - 5))
    if (last && endSub) {
      watch.push([
        last,
        () => {
          if (endAt.current === count) return
          endAt.current = count
          host.emit(id, 'endReached')
        },
      ])
    }
    const first = row(Math.min(count - 1, 4))
    if (first && startSub && anchorBottom) {
      watch.push([
        first,
        () => {
          if (startAt.current === count) return
          startAt.current = count
          host.emit(id, 'startReached')
        },
      ])
    }
    const edge = anchorBottom ? row(from) : row(to - 1)
    if (edge && (anchorBottom ? from > 0 : to < count)) watch.push([edge, () => setLimit((l) => l + WINDOW)])
    if (!watch.length) return
    const io = new IntersectionObserver(
      (entries) => {
        for (const e of entries) if (e.isIntersecting) for (const [target, run] of watch) if (target === e.target) run()
      },
      { root },
    )
    for (const [target] of watch) io.observe(target)
    return () => io.disconnect()
  }, [el, items, from, to, nested, endSub, startSub, anchorBottom, host, id])

  // anchor bottom: open at the end, stay there as items arrive while at the end; older items spliced in at the
  // start leave the rows in view where they are.
  const snap = useRef<{ h: number; t: number; c: number; first: Json } | null>(null)
  const firstKey = items.length ? keyOf(items[0], keyField) : null
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs again whenever the items change
  useLayoutEffect(() => {
    if (!el || !anchorBottom || nested) return
    const s = snap.current
    const atEnd = !s || s.h - s.t - s.c < 24
    if (atEnd) el.scrollTop = el.scrollHeight
    else if (JSON.stringify(s.first) !== JSON.stringify(firstKey)) el.scrollTop = s.t + (el.scrollHeight - s.h)
    snap.current = { h: el.scrollHeight, t: el.scrollTop, c: el.clientHeight, first: firstKey }
  }, [el, anchorBottom, nested, items, firstKey])
  useEffect(() => {
    if (!el || !anchorBottom || nested) return
    const record = () => {
      snap.current = { h: el.scrollHeight, t: el.scrollTop, c: el.clientHeight, first: snap.current?.first ?? null }
    }
    el.addEventListener('scroll', record, { passive: true })
    // Rows that grow (an image, a font) or a List that gets less room (a field under it that grows) while at the end
    // keep the end in view.
    const ro =
      typeof ResizeObserver === 'undefined'
        ? null
        : new ResizeObserver(() => {
            const s = snap.current
            if (s && s.h - s.t - s.c < 24) el.scrollTop = el.scrollHeight
            record()
          })
    const content = el.firstElementChild
    ro?.observe(el)
    if (ro && content) ro.observe(content)
    return () => {
      el.removeEventListener('scroll', record)
      ro?.disconnect()
    }
  }, [el, anchorBottom, nested])

  // Drag and drop between Lists of a group.
  const onDragStart = useCallback(
    (e: DragEvent, key: Json, index: number) => {
      if (!group) return
      e.stopPropagation()
      dragging = { host, group, list: id, key, index }
      e.dataTransfer.effectAllowed = 'move'
      e.dataTransfer.setData('text/plain', typeof key === 'string' ? key : JSON.stringify(key))
      ;(e.currentTarget as HTMLElement).dataset.dragging = 'true'
    },
    [group, host, id],
  )
  const onDragEnd = useCallback(() => {
    dragging = null
    for (const n of document.querySelectorAll<HTMLElement>('[data-dragging]')) delete n.dataset.dragging
    setDropAt(null)
  }, [])
  const placeAt = (e: DragEvent): number => {
    const rows = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>(':scope > [data-row-index]')]
    for (const r of rows) {
      const box = r.getBoundingClientRect()
      if (e.clientY < box.top + box.height / 2) return Number(r.dataset.rowIndex)
    }
    return items.length
  }
  const accepts = () => !!group && dragging?.group === group && dragging.host === host
  const dnd = group
    ? {
        onDragOver: (e: DragEvent) => {
          if (!accepts()) return
          e.preventDefault()
          e.dataTransfer.dropEffect = 'move'
          const at = placeAt(e)
          if (at !== dropAt) setDropAt(at)
        },
        onDragLeave: (e: DragEvent) => {
          if (!(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node | null)) setDropAt(null)
        },
        onDrop: (e: DragEvent) => {
          const d = dragging
          if (!d || !accepts()) return
          e.preventDefault()
          let index = placeAt(e)
          // Where it goes once it is out of its old place.
          if (d.list === id && index > d.index) index -= 1
          setDropAt(null)
          host.emit(id, 'drop', [d.key, index, d.list])
        },
      }
    : {}

  const rows: ReactNode[] = []
  for (let i = from; i < to; i++) {
    const item = items[i]
    const kind = kindField ? itemPath(item, kindField) : 0
    const template = templates[typeof kind === 'number' && kind >= 0 && kind <= 3 ? kind : 0] ?? templates[0]
    const key = keyOf(item, keyField)
    if (dropAt === i) rows.push(<div key="drop" className="nui-drop-line" aria-hidden />)
    rows.push(
      <ListItemRow
        key={typeof key === 'string' ? `s:${key}` : `j:${JSON.stringify(key)}`}
        listId={id}
        item={item}
        itemKey={key}
        index={i}
        template={template}
        divider={dividers && i > 0}
        draggable={!!group}
        onDragStart={onDragStart}
        onDragEnd={onDragEnd}
      />,
    )
  }
  if (dropAt !== null && dropAt >= to) rows.push(<div key="drop" className="nui-drop-line" aria-hidden />)

  const attrs = common(
    p,
    parent,
    fit ? 'nui-list nui-list-fit' : nested ? 'nui-list nui-list-nested' : 'nui-list',
    fit && parent === 'column' ? { flex: '1 1 0' } : undefined,
  )
  const empty = items.length === 0
  const more = fits !== null && items.length > to ? items.length - to : 0
  return (
    <div
      {...attrs}
      ref={setEl}
      data-anchor={anchorBottom ? 'bottom' : undefined}
      data-drop={dropAt !== null || undefined}
    >
      <div className="nui-list-content" style={{ gap, padding: pad }} {...dnd}>
        {refreshes && p.bool('refreshing') ? <RefreshRow /> : null}
        <InVerticalScrollContext.Provider value={true}>
          <Children node={node} slot={0} parent="column" />
          {empty ? <Children node={node} slot={5} parent="column" /> : null}
          {rows}
          {more ? (
            <div className="nui-t-small nui-faint nui-list-more" style={{ height: MORE_LINE }}>
              +{more} more
            </div>
          ) : null}
          <Children node={node} slot={6} parent="column" />
        </InVerticalScrollContext.Provider>
      </div>
    </div>
  )
}

// ── ListRow ──────────────────────────────────────────────────────────────────

function MiddleText({ text, className, style }: { text: string; className: string; style?: CSSProperties }): ReactNode {
  const keep = Math.min(12, Math.floor(text.length / 2))
  if (keep < 2)
    return (
      <span className={`${className} nui-one-line`} style={style}>
        {text}
      </span>
    )
  return (
    <span className={`${className} nui-middle`} style={style} title={text}>
      <span className="nui-middle-start">{text.slice(0, text.length - keep)}</span>
      <span className="nui-middle-end">{text.slice(text.length - keep)}</span>
    </span>
  )
}

/** The time of a row, in a column as wide as the widest there is, so rows line up. */
function RowTime(props: { at: number; zone: string | null; tone: string; height?: number }): ReactNode {
  const { at, zone, tone, height } = props
  const { locale } = useHost().getState().env
  // Ten at night and ten in the morning: AM and PM differ in width, in the format that has them.
  const widest = [22, 10].map((h) => clockText(Date.UTC(2026, 0, 1, h), locale, 'UTC'))
  return (
    <span className="nui-t-code nui-list-row-time" style={{ color: toneColor(tone), height }}>
      {widest.map((text) => (
        <span key={text} aria-hidden>
          {text}
        </span>
      ))}
      <time dateTime={new Date(at).toISOString()}>{clockText(at, locale, zone)}</time>
    </span>
  )
}

function ListRow({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const wide = useContext(WideContext)
  const node = p.node
  const enabled = p.bool('enabled')
  const subtitle = p.str('subtitle')
  const icon = p.str('icon')
  const press = subscribed(p, 'press') ? () => fire(node, 'press') : null
  const long = subscribed(p, 'longPress') ? () => fire(node, 'longPress') : null
  const handlers = usePress(press, long, { enabled, role: press ? 'button' : undefined })
  const leading = (node.slots.get(1)?.length ?? 0) > 0
  const trailing = (node.slots.get(2)?.length ?? 0) > 0
  const time = p.num('time')
  const hue = hueColor(p.en('hue'))
  const depth = Math.max(0, Math.min(8, Math.round(p.num('depth') ?? 0)))
  const lines = Math.max(1, Math.min(3, Math.round(p.num('titleLines') ?? 1)))
  // A schedule is no tree: with a time there is no chevron.
  const opens = p.bool('expandable') && time === null
  const expanded = p.bool('expanded')
  const subtitleTone = p.en('subtitleTone')
  const compact = p.bool('compact') && wide
  const [short, tall] = compact ? [36, 48] : [48, 56]
  const style: CSSProperties = { minHeight: subtitle !== null ? tall : short }
  const titleWeight = p.en('titleWeight')
  // The time and the chevron stay where they are in a row of one line, however many the title takes.
  const first = lines > 1 ? (style.minHeight as number) : undefined
  if (paddingIsZero(p.raw('padding'))) {
    style.paddingInline = compact ? 10 : 14
    if (compact) style.marginInline = 8
  }
  const attrs = common(p, parent, press || long ? 'nui-list-row nui-pressable' : 'nui-list-row', style)
  const under = {
    className: `${p.bool('subtitleMono') ? 'nui-t-idSmall' : 'nui-t-small'} nui-faint`,
    style: subtitleTone && subtitleTone !== 'default' ? { color: toneColor(subtitleTone) } : undefined,
  }
  return (
    <div
      {...attrs}
      {...handlers}
      {...(opens && press ? { 'aria-expanded': expanded } : null)}
      data-selected={p.bool('selected') || undefined}
      data-disabled={!enabled || undefined}
      data-lines={lines > 1 ? lines : undefined}
      data-compact={compact || undefined}
      aria-disabled={!enabled || undefined}
    >
      {time !== null ? (
        <RowTime at={time} zone={p.str('zone')} tone={p.en('timeTone') ?? 'default'} height={first} />
      ) : null}
      {depth ? <span style={{ width: 20 * depth - 12, flexShrink: 0 }} /> : null}
      {opens ? (
        <span className="nui-list-row-opens" data-open={expanded || undefined} style={{ height: first }}>
          <Icon name="chevron-right" size={12} color="var(--nui-muted)" />
        </span>
      ) : null}
      {hue || time !== null ? (
        <span
          className="nui-list-row-stroke"
          style={{ background: hue ?? undefined, marginBlock: subtitle !== null || lines > 1 ? 8 : 14 }}
        />
      ) : null}
      {leading ? (
        <Children node={node} slot={1} parent="row" />
      ) : icon ? (
        <Icon name={icon} size={18} color="var(--nui-muted)" />
      ) : null}
      <div className="nui-list-row-text">
        <span
          className={lines > 1 ? 'nui-t-strong nui-clamp' : 'nui-t-strong nui-one-line'}
          style={{
            color: toneColor(p.en('tone')),
            fontWeight: titleWeight ? WEIGHTS[titleWeight] : undefined,
            WebkitLineClamp: lines > 1 ? lines : undefined,
          }}
        >
          {p.text('title')}
        </span>
        {depth ? <span className="nui-sr">{`, level ${depth + 1}`}</span> : null}
        {subtitle === null ? null : p.bool('subtitleMono') ? (
          <MiddleText text={subtitle} {...under} />
        ) : (
          <span {...under} className={`${under.className} nui-one-line`}>
            {subtitle}
          </span>
        )}
      </div>
      {trailing ? (
        <div className="nui-list-row-trailing">
          <Children node={node} slot={2} parent="row" />
        </div>
      ) : null}
      {p.bool('chevron') ? (
        <span className="nui-list-row-end" style={{ height: first }}>
          <Icon name="chevron-right" size={16} color="var(--nui-dim)" />
        </span>
      ) : null}
    </div>
  )
}

// ── Card ─────────────────────────────────────────────────────────────────────

/** What a Card of each kind stands on; the raised one on what a menu has. */
const GROUNDS: Record<string, string> = {
  card: 'var(--nui-card)',
  quiet: 'var(--nui-nav-active)',
  raised: 'var(--nui-popover)',
  plain: 'transparent',
}

function Card({ p, parent }: NodeProps): ReactNode {
  const fire = useFire()
  const node = p.node
  const press = subscribed(p, 'press') ? () => fire(node, 'press') : null
  const long = subscribed(p, 'longPress') ? () => fire(node, 'longPress') : null
  const handlers = usePress(press, long, { role: press ? 'button' : undefined })
  const tone = p.en('tone') ?? 'default'
  const kind = p.en('kind') ?? 'card'
  const base = p.bool('selected') ? 'var(--nui-elevated)' : GROUNDS[kind]
  const tint = tone === 'default' ? null : toneColor(tone)
  const style: CSSProperties = {
    gap: p.num('gap') ?? 8,
    // A plain one has its ground from the style sheet, which gives it another one under the pointer.
    background: tint ? `color-mix(in srgb, ${tint} 6%, ${base})` : base === GROUNDS.plain ? undefined : base,
  }
  if (tint) style.borderColor = mix(tint, 45)
  const bare = kind === 'raised' || kind === 'plain' || p.bool('flush')
  if (paddingIsZero(p.raw('padding')) && !bare) style.padding = kind === 'quiet' ? '7px 11px' : 14
  const attrs = common(p, parent, press || long ? 'nui-card nui-stretch nui-pressable' : 'nui-card nui-stretch', style)
  return (
    <div
      {...attrs}
      {...handlers}
      data-selected={p.bool('selected') || undefined}
      data-kind={kind}
      data-flush={p.bool('flush') || undefined}
    >
      <Children node={node} slot={0} parent="column" />
    </div>
  )
}

// ── Lanes ────────────────────────────────────────────────────────────────────

/** The narrowest column drawn, whatever `laneWidth` says. */
const MIN_LANE = 120

export type LanesArrangement = { kind: 'pager' } | { kind: 'columns'; width: number; scrolls: boolean }

/** Columns when at least two lanes fit (sharing the width when all do), else one lane per page under tabs. */
export function arrangeLanes(width: number, laneWidth: number, count: number): LanesArrangement {
  const lane = Math.max(MIN_LANE, laneWidth)
  if (!Number.isFinite(width) || width < 2 * lane) return { kind: 'pager' }
  if (count <= 0) return { kind: 'columns', width, scrolls: false }
  return count * lane <= width
    ? { kind: 'columns', width: width / count, scrolls: false }
    : { kind: 'columns', width: lane, scrolls: true }
}

/** The same beside folded lanes: the columns that aren't have `width` for them, two at least (the only one, of one). */
function arrangeBeside(width: number, laneWidth: number, open: number): LanesArrangement {
  const lane = Math.max(MIN_LANE, laneWidth)
  if (width < Math.min(2, open) * lane) return { kind: 'pager' }
  return open * lane <= width
    ? { kind: 'columns', width: open ? width / open : width, scrolls: false }
    : { kind: 'columns', width: lane, scrolls: true }
}

function useWidth(el: HTMLElement | null): number {
  const [width, setWidth] = useState(0)
  useLayoutEffect(() => {
    if (!el) return
    setWidth(el.clientWidth)
    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(() => setWidth(el.clientWidth))
    ro.observe(el)
    return () => ro.disconnect()
  }, [el])
  return width
}

interface LaneMark {
  state?: string
  hue?: string
  icon?: string
  tone?: string
}

/** What stands before a lane's title (catalogue 8): an icon, or a block in a state. */
function LaneSign({ mark }: { mark: LaneMark | null }): ReactNode {
  if (mark?.icon)
    return (
      <span className="nui-lane-mark" aria-hidden="true">
        <Icon name={mark.icon} size={16} color={toneOf(mark.tone) ?? 'var(--nui-muted)'} />
      </span>
    )
  if (!mark?.state && !mark?.hue) return null
  return (
    <span className="nui-lane-mark nui-lane-block" aria-hidden="true">
      <PartBlockBox block={{ state: mark.state ?? 'todo' }} box={[0, 0, 12, 12]} corner={3} color={hueOf(mark.hue)} />
    </span>
  )
}

function LaneTitle({
  title,
  count,
  mark = null,
}: {
  title: string
  count: string | null
  mark?: LaneMark | null
}): ReactNode {
  return (
    <>
      <LaneSign mark={mark} />
      <span className="nui-t-smallStrong nui-lane-title nui-one-line">{title}</span>
      {count ? <span className="nui-t-small nui-lane-count">{count}</span> : null}
    </>
  )
}

/** A folded lane: a strip with its count, its mark and its title written down it; a tap asks the script to unfold it. */
function LaneStrip({
  title,
  count,
  mark,
  onPick,
}: {
  title: string
  count: string | null
  mark: LaneMark | null
  onPick: () => void
}): ReactNode {
  return (
    <button
      type="button"
      className="nui-lane-folded"
      aria-label={count ? `${title}, ${count}` : title}
      onClick={(e) => {
        e.stopPropagation()
        onPick()
      }}
    >
      <span className="nui-lane-strip">
        {count ? <span className="nui-t-small nui-lane-count">{count}</span> : null}
        <LaneSign mark={mark} />
        <span className="nui-t-smallStrong nui-lane-down">{title}</span>
      </span>
    </button>
  )
}

/** The first List under `id`, in the tree's order, that takes what is dragged now. */
function takerOf(host: WebHost, id: number): HostNode | null {
  const node = host.tree.nodes.get(id)
  if (!node || !dragging || dragging.host !== host) return null
  if (node.type === listType && node.props.get(groupTag) === dragging.group) return node
  for (const child of [...node.slots.values()].flat()) {
    const found = takerOf(host, child)
    if (found) return found
  }
  return null
}
const listType = typeTag('List')
const groupTag = propByName(listType, 'dragGroup')?.tag as number

/** A folded lane's strip, and what stands between two columns beside it. */
const STRIP = 48
const APART = 12

function Lanes({ p, parent }: NodeProps): ReactNode {
  const host = useHost()
  const fire = useFire()
  const scope = useContext(ItemContext)
  const node = p.node
  const lanes = node.slots.get(0) ?? []
  const titles = p.strs('titles') ?? []
  const counts = p.strs('counts')
  const selected = Math.min(Math.max(0, p.num('selected') ?? 0), Math.max(0, lanes.length - 1))
  const [el, setEl] = useState<HTMLDivElement | null>(null)
  const [pager, setPager] = useState<HTMLDivElement | null>(null)
  const width = useWidth(el)
  const marks = p.raw('marks')
  const markOf = (i: number) => (Array.isArray(marks) ? (marks[i] as unknown as LaneMark | null) : null) ?? null
  const rawFolded = p.raw('folded')
  const folds = Array.isArray(rawFolded)
  const folded = (i: number) => folds && rawFolded[i] === true
  const open = lanes.filter((_, i) => !folded(i)).length
  // Beside strips, the columns have what those leave, 12 apart.
  const left = folds ? width - (lanes.length - open) * STRIP - (lanes.length - 1) * APART : width
  const arrangement: LanesArrangement = !width
    ? { kind: 'pager' }
    : folds
      ? arrangeBeside(left, p.num('laneWidth') ?? 300, open)
      : arrangeLanes(width, p.num('laneWidth') ?? 300, lanes.length)
  const selectedRef = useRef(selected)
  selectedRef.current = selected
  const choose = useCallback(
    (i: number) => {
      if (!scope) host.setLocal(node.id, 'selected', i)
      fire(node, 'select', [i])
    },
    [fire, host, node, scope],
  )

  // The lane in view follows `selected`; a lane the person swipes to is chosen.
  useEffect(() => {
    if (!pager || arrangement.kind !== 'pager') return
    const target = selected * pager.clientWidth
    if (Math.abs(pager.scrollLeft - target) > 1) pager.scrollTo({ left: target, behavior: 'smooth' })
  }, [pager, selected, arrangement.kind])
  useEffect(() => {
    if (!pager || arrangement.kind !== 'pager') return
    let timer: ReturnType<typeof setTimeout> | null = null
    const settle = () => {
      const i = Math.round(pager.scrollLeft / Math.max(1, pager.clientWidth))
      if (i !== selectedRef.current && i >= 0 && i < lanes.length) choose(i)
    }
    const onScroll = () => {
      if (timer) clearTimeout(timer)
      timer = setTimeout(settle, 120)
    }
    pager.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      if (timer) clearTimeout(timer)
      pager.removeEventListener('scroll', onScroll)
    }
  }, [pager, arrangement.kind, choose, lanes.length])
  // Columns: a change of `selected` brings that column into view.
  const columns = useRef<HTMLDivElement | null>(null)
  useEffect(() => {
    if (arrangement.kind !== 'columns' || !arrangement.scrolls) return
    const col = columns.current?.children[selected] as HTMLElement | undefined
    col?.scrollIntoView?.({ block: 'nearest', inline: 'nearest', behavior: 'smooth' })
  }, [selected, arrangement])

  const attrs = common(p, parent, 'nui-lanes')
  if (arrangement.kind === 'columns') {
    return (
      <div {...attrs} ref={setEl} data-mode="columns">
        <div
          className="nui-lane-columns"
          ref={columns}
          data-scrolls={arrangement.scrolls || undefined}
          data-folds={folds || undefined}
        >
          {lanes.map((laneId, i) => (
            <section
              key={laneId}
              className="nui-lane-column"
              style={{ width: folded(i) ? STRIP : arrangement.width }}
              aria-label={titles[i]}
              data-folded={folded(i) || undefined}
              // A card let go anywhere over a strip goes to the end of the lane's first List of its group.
              onDragOver={
                folded(i)
                  ? (e) => {
                      if (!takerOf(host, laneId)) return
                      e.preventDefault()
                      e.dataTransfer.dropEffect = 'move'
                    }
                  : undefined
              }
              onDrop={
                folded(i)
                  ? (e) => {
                      const list = takerOf(host, laneId)
                      const d = dragging
                      if (!list || !d) return
                      e.preventDefault()
                      const end = (list.items?.length ?? 0) - (d.list === list.id ? 1 : 0)
                      host.emit(list.id, 'drop', [d.key, end, d.list])
                    }
                  : undefined
              }
            >
              {folded(i) ? (
                <LaneStrip
                  title={titles[i] ?? ''}
                  count={counts?.[i] ?? null}
                  mark={markOf(i)}
                  onPick={() => fire(node, 'select', [i])}
                />
              ) : (
                <header className="nui-lane-header">
                  <LaneTitle title={titles[i] ?? ''} count={counts?.[i] ?? null} mark={markOf(i)} />
                </header>
              )}
              <div className="nui-lane-body nui-stretch" hidden={folded(i)}>
                <ParentContext.Provider value="column">
                  <NodeView id={laneId} />
                </ParentContext.Provider>
              </div>
            </section>
          ))}
        </div>
      </div>
    )
  }
  return (
    <div {...attrs} ref={setEl} data-mode="pager">
      <div className="nui-lane-tabs" role="tablist">
        {lanes.map((laneId, i) => (
          <button
            key={laneId}
            type="button"
            role="tab"
            aria-selected={i === selected}
            className="nui-lane-tab"
            data-active={i === selected || undefined}
            onClick={(e) => {
              e.stopPropagation()
              if (i !== selected) choose(i)
            }}
          >
            <LaneTitle title={titles[i] ?? ''} count={counts?.[i] ?? null} mark={markOf(i)} />
          </button>
        ))}
      </div>
      <div className="nui-lane-pager" ref={setPager}>
        {lanes.map((laneId, i) => (
          <section key={laneId} className="nui-lane-page nui-stretch" aria-hidden={i !== selected || undefined}>
            <ParentContext.Provider value="column">
              <NodeView id={laneId} />
            </ParentContext.Provider>
          </section>
        ))}
      </div>
    </div>
  )
}

export const COLLECTIONS_COMPONENTS: Record<string, NodeComponent> = { List, ListRow, Card, Lanes }
