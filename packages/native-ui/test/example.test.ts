/** examples/hello, catalog2, catalog3, catalog5, catalog6, catalog7, catalog8 and widgets build (the known-good bundles for a host) and work in the harness. */

import { createSocket } from 'node:dgram'
import { Resolver } from 'node:dns/promises'
import { readFileSync } from 'node:fs'
import { connect, type Socket } from 'node:net'
import { join } from 'node:path'
import { connect as connectTls } from 'node:tls'
import { beforeAll, describe, expect, it } from 'vitest'
import { calls, files } from '../examples/catalog6/fixtures.mjs'
import { sealedFor, serveOutside } from '../examples/catalog6/outside.mjs'
import { calls as calls7, files as files7, WIDTHS } from '../examples/catalog7/fixtures.mjs'
import { answers as answers8, calls as calls8, NOW as NOW8 } from '../examples/catalog8/fixtures.mjs'
import { buildNativeUi } from '../src/build.mjs'
import { ENUMS, TYPES } from '../src/generated/catalog'
import { createTestHost, type TestHost, type TestHostOptions } from '../src/testing/index.mjs'
import { pkg } from './helpers'

const outfile = join(pkg, 'examples/hello/dist/native.js')
let bundle = ''

beforeAll(async () => {
  const r = await buildNativeUi({ entry: join(pkg, 'examples/hello/src/app.tsx'), outfile, ns: 'hello' })
  expect(r.warnings).toEqual([])
  bundle = readFileSync(outfile, 'utf8')
})

describe('examples/hello', () => {
  it('greets, lists, toasts, offers a menu and remembers', async () => {
    const h = await createTestHost({ bundle, ns: 'hello', ui: { actionMenu: () => 1 } })
    await h.mount('root')
    expect(h.tree()?.props).toMatchObject({ title: 'Hello', subtitle: 'Compact window' })
    expect(h.find('greetings').items).toEqual([])
    await h.press('greet')
    expect(h.toasts.at(-1)).toEqual({ text: 'Type a name first', kind: 'error' })
    await h.type('name', ['A', 'Ada'])
    await h.press('greet')
    expect(h.prop('name', 'value')).toBe('')
    await h.press('add-world')
    expect(h.find('greetings').items).toEqual([
      { key: 'g2', name: 'Hello, world!', note: '#2' },
      { key: 'g1', name: 'Hello, Ada!', note: '#1' },
    ])
    expect(h.storage.get('names')).toEqual(['Hello, world!', 'Hello, Ada!'])
    await h.itemPress('greetings', 'g1')
    expect(h.toasts.at(-1)).toEqual({ text: 'Hello, Ada!', kind: 'info' })
    await h.itemLongPress('greetings', 'g2')
    expect(h.find('greetings').items).toEqual([{ key: 'g1', name: 'Hello, Ada!', note: '#1' }])
    await h.env({ windowClass: 'wide' })
    expect(h.tree()?.props?.subtitle).toBe('Wide window')

    const again = await createTestHost({ bundle, ns: 'hello', storage: { names: ['Hello, Ada!'] } })
    await again.mount('root')
    expect(again.find('greetings').items).toEqual([{ key: 'g1', name: 'Hello, Ada!', note: 'saved' }])
  })
})

describe('examples/catalog2', () => {
  const out = join(pkg, 'examples/catalog2/dist/catalog2.js')
  let source = ''
  beforeAll(async () => {
    const r = await buildNativeUi({ entry: join(pkg, 'examples/catalog2/src/app.tsx'), outfile: out, ns: 'catalog2' })
    expect(r.warnings).toEqual([])
    expect(r.ready?.catalog).toBe(2)
    source = readFileSync(out, 'utf8')
  })
  const open = async (page: string) => {
    const h = await createTestHost({ bundle: source, ns: 'catalog2' })
    await h.mount('root')
    await h.press(`open-${page}`)
    expect(h.deck.at(-1)?.name).toBe(page)
    return h
  }

  it('shows Markdown and reports each link, opening nothing', async () => {
    const h = await open('markdown')
    expect(h.prop('md-last-link', 'text')).toBe('none')
    await h.link('md-doc', 'kan:KAN-12')
    expect(h.prop('md-last-link', 'text')).toBe('kan:KAN-12')
    await h.link('md-doc', 'https://example.com')
    expect(h.prop('md-last-link', 'text')).toBe('https://example.com')
    await h.link('md-dense', 'https://example.com/dense')
    expect(h.prop('md-last-link', 'text')).toBe('https://example.com/dense')
    expect(h.find('md-nolink').props?.events).toBeUndefined()
    expect(h.opened).toEqual([])
  })

  it('sends a Markdown longer than maxMarkdownChars whole (the host cuts it)', async () => {
    const h = await open('markdownLong')
    const text = String(h.prop('md-long', 'text'))
    expect(text.length).toBeGreaterThan(200_000)
    expect(h.prop('md-long-length', 'text')).toBe(String(text.length))
    await h.link('md-long', 'https://example.com/early')
    expect(h.prop('md-long-last-link', 'text')).toBe('https://example.com/early')
    await expect(h.link('md-long', 'https://example.com/past')).rejects.toThrow(/past limits.maxMarkdownChars/)
  })

  it('has five lanes of thirty, and follows the lane in view', async () => {
    const h = await open('lanes')
    const lanes = h.lanes('lanes')
    expect(lanes.titles).toEqual(['Backlog', 'Todo', 'Doing', 'Review', 'Done'])
    expect(lanes.counts).toEqual(['30', '30', '30', '30', '30'])
    expect(lanes.lanes.map((l) => l.props?.testTag)).toEqual([0, 1, 2, 3, 4].map((i) => `lanes-list-${i}`))
    expect(h.keys('lanes-list-4')).toHaveLength(30)
    expect(h.prop('lanes-selected', 'text')).toBe('0')
    await h.select('lanes', 3)
    expect(h.prop('lanes-selected', 'text')).toBe('3')
  })

  it('moves cards across lanes and reorders a plain list', async () => {
    const h = await open('dnd')
    expect(h.lanes('dnd-lanes').counts).toEqual(['5', '3', '2'])
    await h.drop('dnd-list-1', 'c2', 0, 'dnd-list-0')
    expect(h.prop('dnd-last', 'text')).toBe('c2:0:0')
    expect(h.keys('dnd-list-0')).toEqual(['c1', 'c3', 'c4', 'c5'])
    expect(h.keys('dnd-list-1')).toEqual(['c2', 'c6', 'c7', 'c8'])
    expect(h.lanes('dnd-lanes').counts).toEqual(['4', '4', '2'])
    await h.drop('dnd-list-0', 'c1', 3)
    expect(h.prop('dnd-last', 'text')).toBe('c1:3:0')
    expect(h.keys('dnd-list-0')).toEqual(['c3', 'c4', 'c5', 'c1'])
    await h.itemPress('dnd-list-2', 'c9')
    expect(h.prop('dnd-pressed', 'text')).toBe('c9')
    await h.itemLongPress('dnd-list-2', 'c10')
    expect(h.prop('dnd-longpress', 'text')).toBe('c10')
    // The cards and the steps are in different drag groups.
    await expect(h.drop('dnd-reorder', 'c3', 0, 'dnd-list-0')).rejects.toThrow(/not in the drag group "order"/)
    await h.drop('dnd-reorder', 's1', 5)
    expect(h.prop('dnd-order', 'text')).toBe('s2,s3,s4,s5,s6,s1')
    expect(h.prop('dnd-order-last', 'text')).toBe('s1:5')
    // Hues by name in the script, by index on the host.
    expect((h.items('dnd-list-0')[0] as { hue: number }).hue).toBe(3)
  })

  it('fills the width with the board until a card opens, then shows its lane', async () => {
    const h = await open('fill')
    expect(h.prop('fill', 'listFill')).toBe(true)
    expect(h.prop('fill', 'showDetail')).toBeUndefined()
    await h.itemPress('fill-list-2', 'c10')
    expect(h.prop('fill', 'showDetail')).toBe(true)
    expect(h.lanes('fill-lanes').selected).toBe(2)
    expect(h.prop('fill-selected', 'text')).toBe('2')
    expect(h.prop('fill-detail-id', 'text')).toBe('c10')
    await h.link('fill-detail-body', 'kan:KAN-10')
    expect(h.toasts.at(-1)).toEqual({ text: 'kan:KAN-10', kind: 'info' })
    await h.press('fill-close')
    expect(h.prop('fill', 'showDetail')).toBe(false)
  })

  it('draws every hue, by prop and bound in a template', async () => {
    const h = await open('hue')
    for (const hue of ['blue', 'purple', 'teal', 'green', 'amber', 'rose']) {
      for (const part of ['icon', 'badge', 'dot', 'chip']) expect(h.prop(`hue-${part}-${hue}`, 'hue')).toBe(hue)
    }
    expect(h.prop('hue-icon-none', 'hue')).toBeUndefined()
    expect(h.items('hue-list').map((it) => (it as { hue: number }).hue)).toEqual([0, 1, 2, 3, 4, 5, 6])
  })
})

describe('examples/catalog3', () => {
  const out = join(pkg, 'examples/catalog3/dist/catalog3.js')
  let source = ''
  beforeAll(async () => {
    const r = await buildNativeUi({ entry: join(pkg, 'examples/catalog3/src/app.tsx'), outfile: out, ns: 'catalog3' })
    expect(r.warnings).toEqual([])
    expect(r.ready?.catalog).toBe(3)
    source = readFileSync(out, 'utf8')
  })
  const open = async (page: string, options: { ui?: { toast?: () => boolean } } = {}) => {
    const h = await createTestHost({ bundle: source, ns: 'catalog3', ...options })
    await h.mount('root')
    await h.press(`open-${page}`)
    expect(h.deck.at(-1)?.name).toBe(page)
    return h
  }

  it('opens every page without a warning or a violation', async () => {
    for (const page of [
      'overview',
      'checkbox',
      'people',
      'cards',
      'charts',
      'gauges',
      'steps',
      'code',
      'wave',
      'chat',
    ]) {
      const h = await open(page)
      expect(h.violations, page).toEqual([])
      expect(
        h.logs.filter((l) => l.level === 'warn' || l.level === 'error'),
        page,
      ).toEqual([])
    }
  })

  it('lays the overview out like a dashboard: stats, a question card, a chart, gauges, a meter, milestones', async () => {
    const h = await open('overview')
    expect(h.find('ov-agents').props).toMatchObject({ label: 'Agents', value: '6', icon: 'bot', hue: 'purple' })
    expect(h.prop('ov-cost', 'visible')).toBe(false)
    expect(h.find('ov-question').props).toMatchObject({ tone: 'attention' })
    expect(h.find('ov-latency').props).toMatchObject({ kind: 'area', axes: true, legend: ['api', 'db'] })
    expect(h.find('ov-steps').props?.items).toHaveLength(4)
    await h.env({ windowClass: 'wide' })
    expect(h.prop('ov-cost', 'visible')).toBe(true)
  })

  it('keeps the All checkbox in step with the list', async () => {
    const h = await open('checkbox')
    // checked false is the default, so it does not travel.
    expect(h.find('cb-all').props).toMatchObject({ indeterminate: true })
    expect(h.prop('cb-all', 'checked')).toBeUndefined()
    await h.toggle('cb-all')
    expect(h.prop('cb-count', 'text')).toBe('4 of 4 done')
    expect(h.find('cb-all').props).toMatchObject({ checked: true, indeterminate: false })
    await h.toggle('cb-1')
    expect(h.prop('cb-count', 'text')).toBe('3 of 4 done')
    expect(h.find('cb-all').props).toMatchObject({ checked: false, indeterminate: true })
    await h.toggle('cb-stubborn')
    expect(h.prop('cb-stubborn', 'checked')).toBe(false)
  })

  it('reports the point, the step and the line picked, and seeks the waveform', async () => {
    let h = await open('charts')
    await h.select('chart-bar', 4)
    expect(h.prop('chart-picked', 'text')).toBe('bar 4 Fri 30')
    await h.select('chart-line', 0)
    expect(h.prop('chart-picked', 'text')).toBe('line 0 04:00')
    await h.select('stat-p95', 19)
    expect(h.prop('chart-picked', 'text')).toBe('stat 19 228')
    h = await open('steps')
    await h.select('steps-vertical', 3)
    expect(h.prop('steps-picked', 'text')).toBe('3 Apple host')
    h = await open('code')
    await h.select('code-ts', 44)
    expect(h.prop('code-picked', 'text')).toBe('line 44')
    await expect(h.select('code-ts', 39)).rejects.toThrow(/not a line/)
    expect(String(h.prop('code-long', 'text')).length).toBeGreaterThan(200_000)
    h = await open('wave')
    await h.select('wave-voice', 0.75)
    expect(h.prop('wave-progress', 'text')).toBe('75%')
    expect(h.prop('wave-voice', 'progress')).toBe(0.75)
  })

  it('loads older messages at the top and undoes a delete from the toast', async () => {
    const h = await open('chat', { ui: { toast: () => true } })
    expect(h.find('chat-log').props).toMatchObject({ anchor: 'bottom', events: ['startReached'] })
    expect(h.keys('chat-log')).toHaveLength(30)
    await h.emit('chat-log', 'startReached')
    expect(h.keys('chat-log')).toHaveLength(50)
    expect(h.keys('chat-log')[0]).toBe(51)
    await h.press('chat-send')
    expect(h.keys('chat-log').at(-1)).toBe(101)
    await h.press('chat-delete')
    expect(h.toasts.at(-1)).toEqual({ text: 'Deleted message 101', kind: 'info', action: 'Undo' })
    expect(h.prop('chat-state', 'text')).toBe('restored 101')
    expect(h.keys('chat-log').at(-1)).toBe(101)
  })
})

describe('examples/catalog5', () => {
  const out = join(pkg, 'examples/catalog5/dist/catalog5.js')
  const now = Date.UTC(2026, 11, 18, 14, 26)
  let source = ''
  beforeAll(async () => {
    const r = await buildNativeUi({ entry: join(pkg, 'examples/catalog5/src/app.tsx'), outfile: out, ns: 'catalog5' })
    expect(r.warnings).toEqual([])
    expect(r.ready?.catalog).toBe(5)
    source = readFileSync(out, 'utf8')
  })
  const open = async (page: string, windowClass: 'compact' | 'wide' = 'compact') => {
    const h = await createTestHost({ bundle: source, ns: 'catalog5', now, env: { windowClass } })
    await h.mount('root', { now })
    await h.press(`open-${page}`)
    expect(h.deck.at(-1)).toMatchObject({ name: page, params: { now } })
    return h
  }

  it('opens every page, compact and wide, without a warning or a violation', async () => {
    const root = await createTestHost({ bundle: source, ns: 'catalog5' })
    await root.mount('root')
    const pages = root.findAll({ type: 'Button' }).map((b) => String(b.props?.testTag).replace('open-', ''))
    expect(pages).toHaveLength(19)
    for (const page of pages) {
      for (const windowClass of ['compact', 'wide'] as const) {
        const h = await open(page, windowClass)
        expect(h.violations, page).toEqual([])
        expect(
          h.logs.filter((l) => l.level === 'warn' || l.level === 'error'),
          page,
        ).toEqual([])
        h.dispose()
      }
    }
  })

  it('counts down on the host: five seconds later the script hears once', async () => {
    const h = await open('countdown')
    const from = h.messages.length
    await h.tick(4000)
    expect(h.messages.length).toBe(from)
    await h.tick(60_000)
    expect(h.prop('cd-last', 'text')).toBe('ended 1')
  })

  it('says the lane and the mark, the minute, the cell', async () => {
    let h = await open('timeline')
    await h.select('tl-day', 'nightly-report', 'nightly-report-0')
    expect(h.prop('tl-last', 'text')).toBe('nightly-report nightly-report-0')
    expect(h.prop('tl-day', 'selected')).toBe('nightly-report')
    expect((h.prop('tl-limit', 'tracks') as unknown[]).length).toBeGreaterThan(64)
    h = await open('dial')
    await h.slide('dl-today', [870, 900])
    expect(h.prop('dl-minute', 'text')).toBe('15:00')
    expect(h.prop('dl-last', 'text')).toBe('let go at 15:00')
    h = await open('heatgrid')
    await h.select('hg-week', 2, 8)
    expect(h.prop('hg-last', 'text')).toBe('Sunday 08:00')
    expect(h.prop('hg-week', 'selected')).toEqual([2, 8])
  })

  it('edits a schedule in its sentence, and goes back to an older version', async () => {
    let h = await open('sentence')
    await h.select('sn-schedule', 'time')
    await h.pick('sn-time', '10:30')
    await h.select('sn-schedule', 'days')
    expect(h.findAll('sn-time')).toEqual([])
    await h.press('sn-choice-Monday')
    expect(h.prop('sn-last', 'text')).toBe('Monday 10:30 São Paulo')
    h = await open('slider')
    await h.slide('sl-history', [2, 1])
    expect(h.prop('sl-history', 'label')).toBe('Mon 17:40')
    await h.slide('sl-share', [40, 55])
    expect(h.prop('sl-last', 'text')).toBe('version 1, share 55')
  })

  it('edits a value against what is saved, and diffs the two', async () => {
    const h = await open('value')
    await h.edit('vv-edit', ['items', 0, 'qty'], 4)
    expect(h.prop('vv-last', 'text')).toBe('items[0].qty = 4')
    expect(h.prop('vv-edit', 'value')).toEqual(h.prop('vv-edit-diff', 'after'))
    expect(h.prop('vv-edit', 'value')).not.toEqual(h.prop('vv-edit', 'base'))
    await h.edit('vv-edit', ['coupon'], 'WINTER')
    await h.press('vv-discard')
    expect(h.prop('vv-edit', 'value')).toEqual(h.prop('vv-edit', 'base'))
    expect(h.prop('vv-null', 'value')).toEqual([null])
    expect(h.prop('vv-unset', 'value')).toBeUndefined()
  })

  it('sorts, filters and pages the grid; a compact window filters with a Meter', async () => {
    const h = await open('grid', 'wide')
    expect(h.keys('dg-orders')).toHaveLength(60)
    await h.sort('dg-orders', 'total')
    const totals = (h.items('dg-orders') as { cells: number[] }[]).map((r) => r.cells[2])
    expect(totals).toEqual([...totals].sort((a, b) => a - b))
    await h.filter('dg-orders', 'status', 'refunded')
    expect(new Set((h.items('dg-orders') as { cells: string[] }[]).map((r) => r.cells[1]))).toEqual(
      new Set(['refunded']),
    )
    await h.filter('dg-orders', 'status', 'refunded')
    await h.emit('dg-orders', 'endReached')
    expect(h.keys('dg-orders')).toHaveLength(120)
    await h.select('dg-orders', h.keys('dg-orders')[0] as string)
    expect(h.prop('dg-count', 'text')).toMatch(/^120 of 500 loaded, order_\d+ picked$/)
    expect(h.findAll('dg-filter')).toEqual([])
    await h.press('dg-none')
    expect([h.keys('dg-orders').length, h.prop('dg-count', 'text')]).toEqual([
      0,
      expect.stringMatching(/^0 of 0 loaded/),
    ])
    await h.press('dg-none')
    await h.env({ windowClass: 'compact' })
    await h.select('dg-filter', 3)
    expect(h.prop('dg-filter', 'selected')).toBe(3)
    expect(h.keys('dg-orders').length).toBeLessThan(60)
  })

  it('goes inside a tile and back, and lights a node', async () => {
    let h = await open('treemap')
    await h.select('tm-scopes', 'orders')
    await h.open('tm-scopes', 'orders')
    expect(h.prop('tm-last', 'text')).toBe('orders none')
    await expect(h.select('tm-scopes', 'orders')).rejects.toThrow(/not a tile/)
    await h.press('tm-back')
    await expect(h.open('tm-scopes', 'archive')).rejects.toThrow(/not a tile/)
    h = await open('flow')
    await h.select('fl-state', 'w:auth')
    expect(h.prop('fl-last', 'text')).toBe('w:auth')
    await h.press('fl-clear')
    expect(h.prop('fl-state', 'selected')).toBeUndefined()
  })

  it('uses what the older types got: bars, a control in a Stat, a family of rows, a Meter to tap', async () => {
    let h = await open('chart')
    await h.select('ch-runs', 3)
    expect(h.prop('ch-runs', 'selected')).toBe(3)
    await h.tick(30_000)
    await h.select('ch-live', 26)
    expect(h.prop('ch-last', 'text')).toBe('live 26')
    await expect(h.select('ch-live', 1)).rejects.toThrow(/not a point/)
    const before = h.prop('ch-live', 'series') as number[]
    await h.press('ch-write')
    expect(h.prop('ch-live', 'series')).toEqual([...before.slice(3), 0, 0, 5])
    expect(h.prop('ch-live', 'live')).toEqual({ at: now + 27_000, every: 10_000 })
    h = await open('stat')
    await h.slide('st-slider', [40, 45])
    expect(h.prop('st-share', 'text')).toBe('45%')
    await h.toggle('st-switch')
    await expect(h.slide('st-slider', 50)).rejects.toThrow(/not enabled/)
    h = await open('rows')
    expect(h.prop('rw-yesterday', 'depth')).toBe(1)
    await h.press('rw-console-runs')
    expect(h.findAll('rw-yesterday')).toEqual([])
    expect(h.prop('rw-console-runs', 'expanded')).toBe(false)
    h = await open('meter')
    await h.select('mt-status', 2)
    expect(h.prop('mt-last', 'text')).toBe('all 214')
  })

  it('takes a key off the feed when its countdown ends', async () => {
    const h = await open('feed')
    expect(h.keys('fd-list')).toHaveLength(40)
    const ends = (h.items('fd-list') as { id: number; until: number | null }[]).filter((c) => c.until)
    const last = ends[ends.length - 1]
    await h.tick(last.until! - now)
    expect(h.keys('fd-list')).not.toContain(last.id)
    await h.press('fd-add')
    expect(h.keys('fd-list')[0]).toBe(41)
  })
})

describe('examples/widgets', () => {
  const out = join(pkg, 'examples/widgets/dist/widgets.js')
  let source = ''
  let declared: { id: string; sizes: string[] }[] = []
  beforeAll(async () => {
    const r = await buildNativeUi({ entry: join(pkg, 'examples/widgets/src/app.tsx'), outfile: out, ns: 'widgets' })
    expect(r.warnings).toEqual([])
    expect(r.ready?.catalog).toBe(3)
    declared = r.widgets as typeof declared
    source = readFileSync(out, 'utf8')
  })
  const BOX = { S: { w: 170, h: 170 }, M: { w: 358, h: 170 }, L: { w: 358, h: 358 }, XL: { w: 740, h: 358 } }

  it('declares machine, inbox and projects, and mounts each at each of its sizes', async () => {
    expect(declared.map((w) => [w.id, w.sizes.join(' ')])).toEqual([
      ['machine', 'S M L XL'],
      ['inbox', 'S M L'],
      ['projects', 'S M L XL'],
    ])
    const h = await createTestHost({ bundle: source, ns: 'widgets' })
    for (const w of declared) {
      for (const size of w.sizes as (keyof typeof BOX)[]) {
        const inst = await h.mountWidget(w.id, {}, { size, ...BOX[size] })
        expect(h.tree(inst)?.type).toBe('Widget')
      }
    }
    expect(h.errors).toEqual([])
    expect(h.logs.filter((l) => l.level === 'warn')).toEqual([])
  })

  it('shows as many metrics as the size allows, each with its series behind it', async () => {
    const h = await createTestHost({ bundle: source, ns: 'widgets' })
    const stats = () => h.findAll({ type: 'Stat' })
    const inst = await h.mountWidget(
      'machine',
      { metrics: ['cpu', 'ram', 'temp', 'gpu', 'disk'] },
      { size: 'M', ...BOX.M },
    )
    expect(stats().map((s) => s.props?.label)).toEqual(['CPU', 'Memory'])
    expect(stats().map((s) => [s.props?.chart, (s.props?.series as number[]).length])).toEqual([
      ['backdrop', 30],
      ['backdrop', 30],
    ])
    expect(h.find('machine-stats').props).toMatchObject({ weight: 1 })
    await h.resizeWidget(inst, { size: 'S', ...BOX.S })
    expect(stats()).toHaveLength(1)
    await h.resizeWidget(inst, { size: 'L', ...BOX.L })
    expect(h.find('machine-stats').slots?.children).toHaveLength(2) // two rows of two
    await h.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    expect(h.find('machine-stats').slots?.children?.map((r) => r.slots?.children?.length)).toEqual([3, 2])
    await h.setWidgetParams(inst, { window: '1h' })
    expect(h.prop('machine', 'subtitle')).toBe('workstation · 1h')
  })

  it('offers the chart layout at L and XL only, and its threshold with it', async () => {
    const h = await createTestHost({ bundle: source, ns: 'widgets' })
    expect(h.widgetForm('machine', 'M')).toEqual(['metrics', 'window'])
    expect(h.widgetForm('machine', 'L')).toEqual(['metrics', 'window', 'layout'])
    expect(h.widgetForm('machine', 'XL', { layout: 'chart' })).toEqual(['metrics', 'window', 'layout', 'threshold'])
    expect(h.widgetForm('machine', 'M', { layout: 'chart' })).toEqual(['metrics', 'window'])

    const inst = await h.mountWidget('machine', { layout: 'chart' }, { size: 'XL', ...BOX.XL })
    expect(h.find('machine-chart').slots?.children?.[0].type).toBe('Chart')
    expect(h.findAll({ type: 'Stat' })).toHaveLength(4)
    expect(h.findAll({ type: 'Stat' })[0].props?.series).toBeUndefined()
    await h.resizeWidget(inst, { size: 'L', ...BOX.L })
    expect(h.find('machine-chart').slots?.children?.map((c) => c.type)).toEqual(['Chart', 'Row'])
    // At M the layout is not offered, and the kept value draws nothing different.
    await h.resizeWidget(inst, { size: 'M', ...BOX.M })
    expect(h.findAll({ type: 'Chart' })).toEqual([])
    expect(h.findAll({ type: 'Stat' }).map((s) => s.props?.chart)).toEqual(['backdrop', 'backdrop'])
    await h.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    expect(h.findAll({ type: 'Chart' })).toHaveLength(1)
    expect(h.errors).toEqual([])
  })

  it('filters the asks, counts them and fits the list', async () => {
    const h = await createTestHost({ bundle: source, ns: 'widgets' })
    const inst = await h.mountWidget('inbox', {}, { size: 'M', ...BOX.M })
    expect(h.prop('inbox', 'badge')).toBe('5')
    expect(h.prop('inbox-list', 'fit')).toBe(true)
    await h.setWidgetParams(inst, { kinds: ['approval'], working: true })
    expect(h.prop('inbox', 'badge')).toBe('2')
    expect(h.prop('inbox', 'subtitle')).toBe('Chat · 2 working')
    expect(h.items('inbox-list')).toHaveLength(2)
    await h.setWidgetParams(inst, { search: 'nothing like this' })
    expect(h.prop('inbox', 'tone')).toBe('default')
  })

  it('shows the chosen projects, all three when none is chosen', async () => {
    const h = await createTestHost({ bundle: source, ns: 'widgets' })
    const inst = await h.mountWidget('projects', {}, { size: 'L', ...BOX.L })
    expect(h.prop('projects', 'badge')).toBe('3 active')
    await h.setWidgetParams(inst, { projects: ['system'] })
    expect(h.prop('projects', 'badge')).toBe('1 active')
  })
})

describe('examples/catalog6', () => {
  const out = join(pkg, 'examples/catalog6/dist/catalog6.js')
  const now = Date.UTC(2026, 11, 18, 14, 26)
  let source = ''
  beforeAll(async () => {
    const r = await buildNativeUi({ entry: join(pkg, 'examples/catalog6/src/app.tsx'), outfile: out, ns: 'catalog6' })
    expect(r.warnings).toEqual([])
    expect(r.ready?.catalog).toBe(6)
    expect(r.widgets.map((w) => w.id)).toEqual(['last-click'])
    source = readFileSync(out, 'utf8')
  })
  const open = async (page: string, options: Partial<TestHostOptions> = {}) => {
    const h = await createTestHost({ bundle: source, ns: 'catalog6', now, calls, ...options })
    await h.mount('root', { now })
    await h.press(`open-${page}`)
    return h
  }
  const last = (h: TestHost, prefix: string) => h.prop(`${prefix}-last`, 'text')

  it('opens every page, compact and wide, without a warning or a violation', async () => {
    const root = await createTestHost({ bundle: source, ns: 'catalog6', now, calls })
    await root.mount('root')
    const pages = root.findAll({ type: 'Button' }).map((b) => String(b.props?.testTag).replace('open-', ''))
    expect(pages).toHaveLength(24)
    for (const page of pages) {
      for (const windowClass of ['compact', 'wide'] as const) {
        const h = await open(page, { env: { windowClass } })
        // One shortcut is wrong on purpose: hosts skip it.
        expect(h.violations, page).toEqual([])
        expect(
          h.logs.filter((l) => l.level === 'warn' || l.level === 'error'),
          page,
        ).toEqual([])
        h.dispose()
      }
    }
  })

  it('serves its files right: pictures, recordings and pages', async () => {
    let h = await open('image')
    expect(await h.readFile('im-file')).toMatchObject({ mime: 'image/png', size: files['cart-after.png'].bytes.length })
    expect((await h.readFile('im-natural')).mime).toBe('image/webp')
    await expect(h.readFile('im-missing')).rejects.toMatchObject({ code: 'not_found' })
    await expect(h.readFile('im-too-big')).rejects.toThrow(/too_big/)
    await expect(h.readFile('im-text')).rejects.toThrow(/unsupported/)
    await expect(h.readFile('im-other')).rejects.toMatchObject({ code: 'forbidden' })
    h = await open('video')
    const { bytes, mime } = await h.readFile('vd-checkout', { chunkBytes: 50_000 })
    expect(mime).toBe('video/mp4')
    expect(new TextDecoder().decode(bytes.subarray(4, 8))).toBe('ftyp')
    h = await open('sealed')
    expect(new TextDecoder().decode((await h.readFile('rp-page')).bytes)).toMatch(/^<!DOCTYPE html>/)
  })

  it('goes from a picture to all of it, and says where the person went', async () => {
    const h = await open('artifact')
    await h.press('ab-picture', 0.5, 0.2)
    expect(h.deck.at(-1)).toMatchObject({ name: 'zoom', params: { path: 'cart-after.png' } })
    await h.region('zm-picture', [0.25, 0.25, 0.5, 0.5])
    expect(last(h, 'zm')).toBe('0.25, 0.25, 0.50, 0.50')
  })

  it.each([
    ['zoom', 'zm-picture', 21, 'zm-near', 'zm-whole'],
    ['screen', 'rs-screen', 25, 'rs-near', 'rs-whole'],
  ] as const)('goes back to the same place at each press of its button (%s)', async (page, picture, prop, near, whole) => {
    const h = await open(page)
    const { id } = h.find(picture)
    const from = h.ops.length
    for (const button of [near, near, whole, whole]) {
      await h.press(button)
      await h.region(picture, [0.5, 0.5, 0.25, 0.25])
    }
    const asked = h.ops.slice(from).flatMap((op) => (op[0] === 2 && op[1] === id && op[2] === prop ? [op[3]] : []))
    expect(asked).toHaveLength(4)
    expect(asked[1]).toEqual(asked[0])
    expect(asked.slice(2)).toEqual([null, null])
  })

  it('goes back to the same mark of a recording', async () => {
    const h = await open('video')
    const { id } = h.find('vd-checkout')
    const from = h.ops.length
    for (let i = 0; i < 2; i++) {
      await h.press('vd-at-10')
      await h.time('vd-checkout', 12)
    }
    expect(h.ops.slice(from).filter((op) => op[0] === 2 && op[1] === id && op[2] === 22)).toHaveLength(2)
  })

  it('has a page whose ways out lead to an address that knows who came', async () => {
    const outside = await serveOutside()
    try {
      const page = sealedFor(outside.address)
      expect(page).toContain(`const GIVEN = '${outside.address}'`)
      expect(page).not.toMatch(/__(OUT|NAMES)__/)
      // As the page was written, before any script: to the address, and to names that say which way.
      const names = `acme.test:${new URL(outside.address).port}`
      expect(
        [...page.split('<script>')[0].matchAll(/<link rel="([a-z-]+)" href="([^"]+)">/g)].map((m) => m.slice(1)),
      ).toEqual([
        ['preconnect', outside.address],
        ['preconnect', `https://preconnect-page.${names}/`],
        ['dns-prefetch', `https://dns-page.${names}/`],
      ])
      // One script, whole: no </script> written inside it ends it early.
      const [, script, ...rest] = page.split(/<\/?script>/)
      expect(rest).toHaveLength(1)
      expect(() => new Function(script)).not.toThrow()
      // What a browser fetches and draws ahead goes past a Content-Security-Policy.
      const rules: { type: string; textContent: string }[] = []
      const rule = /const ahead = [\s\S]*?\n {2}\}\n/.exec(script)?.[0]
      const ahead = new Function('OUT', 'NAMES', 'TAG', 'document', `${rule}; return ahead`)(
        outside.address,
        names,
        'script',
        { createElement: () => ({}), head: { append: (it: (typeof rules)[0]) => rules.push(it) } },
      )
      for (const kind of ['prefetch', 'prerender']) {
        expect(script).toContain(`ahead('${kind}')`)
        ahead(kind)
        expect(rules.at(-1)?.type).toBe('speculationrules')
        const urls = [`${outside.address}${kind}`, `https://${kind}.${names}/`]
        expect(JSON.parse(rules.at(-1)?.textContent ?? '')).toEqual({
          [kind]: [{ source: 'list', urls, eagerness: 'immediate' }],
        })
      }
      expect(outside.came).toEqual([])
      await fetch(`${outside.address}a.js`)
      const { hostname, port } = new URL(outside.address)
      const socket = new WebSocket(`ws://${hostname}:${port}/socket`)
      await new Promise((done, failed) => {
        socket.onopen = done
        socket.onerror = failed
      })
      expect(outside.came[0]).toBe('connection')
      // The second may come over the connection of the first.
      expect(outside.came.filter((what) => what !== 'connection')).toEqual(['GET /a.js', 'GET /socket'])
      const peer = createSocket('udp4')
      const request = Buffer.alloc(20)
      request.writeUInt16BE(1, 0)
      request.writeUInt32BE(0x2112a442, 4)
      const answer = await new Promise<Buffer>((done) => {
        peer.once('message', done)
        peer.send(request, Number(port), hostname)
      })
      expect(answer.readUInt16BE(0)).toBe(0x0101)
      expect(answer.readUInt16BE(26) ^ 0x2112).toBe(peer.address().port)
      expect(outside.came.at(-1)).toBe('stun')
      peer.close()
    } finally {
      await outside.close()
    }
  })

  it('goes on after a first message that is cut short', async () => {
    const outside = await serveOutside()
    try {
      const { hostname, port } = new URL(outside.address)
      const socket = connect({ host: hostname, port: Number(port) })
      const closed = new Promise<void>((done) => socket.on('close', () => done()))
      socket.write(Buffer.from('16030100050100000103', 'hex'))
      await closed
      expect(outside.came).toEqual(['connection', 'hello'])
      expect((await fetch(`${outside.address}fetch`)).status).toBe(200)
    } finally {
      await outside.close()
    }
  })

  it('counts the connections with no request, and the names somebody asks for', async () => {
    const outside = await serveOutside({ dns: 0 })
    const { hostname, port } = new URL(outside.address)
    const at = { host: hostname, port: Number(port) }
    const ended = (socket: Socket) =>
      new Promise<void>((done) => {
        socket.on('error', () => {})
        socket.on('close', () => done())
      })
    try {
      const silent = connect(at)
      await new Promise((done) => silent.once('connect', done))
      await ended(connectTls({ ...at, servername: 'preconnect-page.acme.test' }))
      await ended(connectTls(at))
      const resolver = new Resolver()
      resolver.setServers([`${hostname}:${outside.dns}`])
      expect(outside.dns).not.toBe(at.port)
      expect(await resolver.resolve4('Dns-Page.acme.test')).toEqual([hostname])
      await expect(resolver.resolve6('dns-page.acme.test')).rejects.toMatchObject({ code: 'ENODATA' })
      await expect(resolver.resolve4('somebody.example')).rejects.toMatchObject({ code: 'ENOTFOUND' })
      await fetch(`${outside.address}fetch`, { headers: { connection: 'close' } })
      const count = {
        connections: 4,
        bare: 3,
        names: ['preconnect-page.acme.test', 'dns-page.acme.test'],
        visits: [
          'hello preconnect-page.acme.test',
          'hello',
          'name dns-page.acme.test',
          'name dns-page.acme.test',
          'GET /fetch',
        ],
      }
      // Asking is no visit, however often.
      for (let i = 0; i < 2; i++) expect(await (await fetch(`${outside.address}count`)).json()).toEqual(count)
      expect(outside.count()).toEqual(count)
      silent.destroy()
    } finally {
      await outside.close()
    }
  })

  it('serves the page with the headers of a host, the ones the catalogue says', async () => {
    const outside = await serveOutside()
    try {
      const answer = await fetch(outside.page)
      expect(await answer.text()).toBe(sealedFor(outside.address))
      const said = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8')).media.sealed
      expect(said).toContain(`in its header: ${answer.headers.get('content-security-policy')}.`)
      expect(said).toContain(`Connection-Allowlist: ${answer.headers.get('connection-allowlist')},`)
      const open = await fetch(`${outside.page}open`)
      expect(open.headers.get('content-security-policy') ?? open.headers.get('connection-allowlist')).toBeNull()
      // None of it is a way out of the page.
      expect(outside.count()).toEqual({ connections: 0, bare: 0, names: [], visits: [] })
    } finally {
      await outside.close()
    }
  })

  it('follows a drag of the pictures', async () => {
    const h = await open('snap')
    await h.select('sp-center', 3)
    expect(h.prop('sp-center', 'at')).toBe(3)
    expect(last(h, 'sp')).toBe('center 3')
  })

  it('opens pictures and links of the text', async () => {
    const h = await open('markdown')
    await h.open('md-article', 'https://acme.test/recordings/checkout.mp4')
    expect(last(h, 'md')).toBe('open https://acme.test/recordings/checkout.mp4')
    await h.link('md-links', 'https://acme.test/runs/9f2c1ab')
    expect(last(h, 'md')).toBe('link https://acme.test/runs/9f2c1ab')
  })

  it('keeps the marks through a filter, and three at most where the script says so', async () => {
    const h = await open('rows', { env: { windowClass: 'wide' } })
    await h.press('dg-only-shipped')
    await h.checkAll('dg-letters')
    expect(h.prop('dg-letters', 'checked')).toHaveLength(12)
    expect(h.prop('dg-put-back', 'text')).toBe('Put back 12')
    await h.press('dg-only-all')
    for (const key of ['m2', 'm3', 'm4']) await h.check('dg-few', key)
    expect(h.prop('dg-few', 'checked')).toEqual(['m1', 'm2', 'm3'])
  })

  it('shows the own lines of a file in a patch, and still says the position picked', async () => {
    const h = await open('patch')
    const own = [null, 12, 13, 14, 15, 15, 16, 17, 18, 19, null, 1039, 1040, 1040, 1041, 1042, 1043]
    expect(h.prop('pt-own', 'numbers')).toEqual(own)
    const lines = (h.prop('pt-own', 'text') as string).split('\n')
    expect(lines).toHaveLength(own.length)
    // Marked: the second hunk's title. Numbered in the short one: the first hunk, whole.
    const second = lines.map((line) => line.startsWith('@@')).lastIndexOf(true)
    expect(h.prop('pt-own', 'highlight')).toEqual([second + 1])
    expect(h.prop('pt-short', 'numbers')).toEqual(own.slice(0, second))
    await h.select('pt-own', 12)
    expect(last(h, 'pt')).toBe('12 shows 1039')
    await h.select('pt-own', 11)
    expect(last(h, 'pt')).toBe('11 shows nothing')
    await expect(h.select('pt-own', 1039)).rejects.toThrow(/1039 is not a line of CodeView/)
    expect(h.prop('pt-counted', 'numbers')).toBeUndefined()
  })

  it('puts the cells past the limit in a tone, and says so in words', async () => {
    const h = await open('details')
    const toned = () =>
      (h.items('dt-grid') as { key: string; cells: string[]; tones?: (string | null)[] }[])
        .filter((r) => r.tones)
        .map((r) => [r.key, r.cells[1], r.tones])
    expect(toned()).toEqual([['o4813', '5, gave up', [null, 'danger']]])
    await h.press('dt-limit-3')
    expect(toned()).toEqual([
      ['o4813', '5, gave up', [null, 'danger']],
      ['o4814', '3, gave up', [null, 'danger']],
    ])
  })

  it('has a clock that counts up at a size, and tracks that are muted', async () => {
    const h = await open('time')
    expect(h.prop('tm-clock', 'size')).toBe(72)
    expect(h.prop('tm-role', 'size')).toBeUndefined()
    const tracks = h.prop('tm-lanes', 'tracks') as { id: string; muted?: boolean }[]
    expect(tracks.filter((t) => t.muted).map((t) => t.id)).toEqual(['digest', 'sync'])
    await h.select('tm-lanes', 'digest', 'failed')
    expect(last(h, 'tm')).toBe('digest failed')
  })

  it('says why under each name, in its tone, also from an item of a List', async () => {
    const h = await open('keys')
    const tones = [0, 1, 2, 3, 4].map((i) => h.prop(`ky-row-${i}`, 'subtitleTone'))
    expect(tones).toEqual(['danger', 'attention', undefined, 'success', undefined])
    expect(h.prop('ky-row-2', 'subtitleMono')).toBe(true)
    const feed = await open('feed')
    const row = feed.ops.find((op) => op[0] === 1 && op[2] === TYPES.ListRow.tag)
    const bound = feed.ops.find((op) => op[0] === 2 && op[1] === row?.[1] && op[2] === 31)
    expect(bound?.[3]).toEqual({ $item: 'tone' })
    const items = feed.items('fd-list') as { tone: number }[]
    expect(items.slice(0, 2).map((i) => i.tone)).toEqual([ENUMS.tone.indexOf('warning'), 0])
  })

  it('answers keys, the detail before the list, and none under a sheet', async () => {
    const h = await open('keys')
    await h.shortcut('j')
    await h.shortcut('enter')
    await h.shortcut('j')
    expect(last(h, 'ky')).toBe('detail next')
    await h.shortcut('mod+arrowleft')
    await h.shortcut('mod+shift+arrowdown')
    expect(last(h, 'ky')).toBe('list both')
    await h.press('ky-sheet')
    await expect(h.shortcut('j')).rejects.toThrow(/Sheet/)
  })

  it('answers the keys of both pages side by side, and on a phone those of the one on top', async () => {
    const wide = await open('keys', { env: { windowClass: 'wide' } })
    await wide.press('ky-row-2')
    await wide.shortcut('j')
    expect(last(wide, 'ky')).toBe('detail next')
    await wide.shortcut('k')
    expect(last(wide, 'ky')).toBe('list previous')
    const phone = await open('keys')
    await phone.press('ky-row-2')
    await expect(phone.shortcut('k')).rejects.toThrow(/no Page on screen/)
  })

  it('asks for the microphone at the first hold, and records at the second', async () => {
    const h = await open('mic')
    await h.hold('mc-hold', 'start')
    expect(last(h, 'mc')).toBe('stopped after 0.0 s')
    await expect(h.hold('mc-hold', 'release')).rejects.toThrow(/release can't come before start/)
    await h.hold('mc-hold', 'start')
    await h.speak(1000)
    await h.hold('mc-hold', 'release')
    expect(last(h, 'mc')).toBe('stopped after 1.0 s')
  })

  it('records while the button is held, and to where it says later', async () => {
    const h = await open('mic', { micAllowed: true })
    await h.hold('mc-hold', 'start')
    await h.speak(1000)
    await h.hold('mc-hold', 'release')
    expect(last(h, 'mc')).toBe('stopped after 1.0 s')
    await h.press('mc-later')
    await h.speak(2000)
    await h.press('mc-stop')
    expect(last(h, 'mc')).toBe('stopped after 2.0 s')
    expect(h.recordings.map((r) => r.chunks.reduce((ms, c) => ms + c.ms, 0))).toEqual([1000, 2000])
    expect(h.recordings[1].chunks.at(-1)?.args).toMatchObject({ session: 's2', last: true })
  })

  it('opens the Chat, and the app from its widget', async () => {
    const h = await open('chat', { ui: { chat: (asked) => !('session' in asked) || asked.session === 'demo-session' } })
    for (const [button, says] of [
      ['ch-start', 'start: opened'],
      ['ch-open', 'open: opened'],
      ['ch-gone', 'gone: not opened'],
      ['ch-empty', 'empty: invalid'],
    ]) {
      await h.press(button)
      expect(last(h, 'ch')).toBe(says)
    }
    const home = await createTestHost({ bundle: source, ns: 'catalog6', now, calls })
    await home.mountWidget('last-click')
    await home.press('wg-open')
    expect(home.deck.map((c) => c.name)).toEqual(['root', 'zoom'])
  })
})

describe('examples/catalog7', () => {
  type Named = { name: string }
  const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
  const NEW = new Set(['Canvas', 'Compare', 'Blocks', 'Pin'])
  const out = join(pkg, 'examples/catalog7/dist/catalog7.js')
  let source = ''
  beforeAll(async () => {
    const r = await buildNativeUi({ entry: join(pkg, 'examples/catalog7/src/app.tsx'), outfile: out, ns: 'catalog7' })
    expect(r.warnings).toEqual([])
    expect(r.ready?.catalog).toBe(7)
    expect(r.widgets.map((w) => w.id)).toEqual(['round', 'canvas'])
    source = readFileSync(out, 'utf8')
  })
  const host = (options: Partial<TestHostOptions> = {}) =>
    createTestHost({ bundle: source, ns: 'catalog7', calls: calls7, ...options })
  const open = async (page: string, params: Record<string, string | object> = {}, options = {}) => {
    const h = await host(options)
    await h.mount('root', JSON.parse(JSON.stringify(params)))
    await h.press(`open-${page}`)
    return h
  }
  const last = (h: TestHost, prefix: string) => h.prop(`${prefix}-last`, 'text') as string
  const boardsOf = (h: TestHost, canvas: string) =>
    h.prop(canvas, 'boards') as { id: string; files?: { w: number }[] }[]

  it('opens every page, compact and wide, and its widgets, without a warning or a violation', async () => {
    const clean = (h: TestHost, name: string) => {
      expect(h.violations, name).toEqual([])
      const said = h.logs.filter((l) => l.level === 'warn' || l.level === 'error')
      expect(said, name).toEqual([])
      h.dispose()
    }
    const root = await host()
    await root.mount('root')
    const pages = root.findAll({ type: 'Button' }).map((b) => String(b.props?.testTag).replace('open-', ''))
    expect(pages).toHaveLength(19)
    for (const page of pages) {
      for (const windowClass of ['compact', 'wide'] as const)
        clean(await open(page, {}, { env: { windowClass } }), page)
    }
    for (const id of ['round', 'canvas']) {
      const h = await host()
      await h.mountWidget(id)
      clean(h, id)
    }
  })

  it('draws every type of the catalogue, and uses every prop and event it added', async () => {
    const used = new Map<string, Set<string>>()
    const see = (node: { type: string; props?: Record<string, unknown>; slots?: object }) => {
      const props = used.get(node.type) ?? new Set()
      used.set(node.type, props)
      const { events, ...rest } = node.props ?? {}
      for (const name of [...Object.keys(rest), ...((events as string[]) ?? []).map((e) => `on ${e}`)]) props.add(name)
    }
    const root = await host()
    await root.mount('root')
    for (const b of root.findAll({ type: 'Button' })) {
      const h = await open(String(b.props?.testTag).replace('open-', ''))
      for (const act of h.findAll({ type: 'Chip' })) await h.press(String(act.props?.testTag))
      for (const type of [...NEW, 'HtmlView']) {
        for (const node of h.findAll({ type }, { templates: true })) see(node)
      }
      h.dispose()
    }
    // What catalogues 8 and 10 gave them since.
    const later: Record<string, string[]> = {
      Blocks: ['hue', 'selected', 'side', 'columns', 'on select'],
      Pin: ['size'],
    }
    for (const { name, props, events } of catalog.types.filter((t: Named) => NEW.has(t.name))) {
      const all = [...props.map((p: Named) => p.name), ...events.map((e: string) => `on ${e}`)]
      expect(
        all.filter((p: string) => !used.get(name)?.has(p) && !later[name]?.includes(p)),
        name,
      ).toEqual([])
    }
    const added = ['page', 'resize', 'fold', 'cover', 'on frame', 'on end']
    expect(added.filter((p) => !used.get('HtmlView')?.has(p))).toEqual([])
  })

  it('serves its files right, each width as wide as it says, and fails as it should', async () => {
    const h = await open('checkout')
    const picture = (name: string) => h.readFile({ fn: 'catalog7::file', payload: { path: name } }, { as: 'picture' })
    for (const board of [...boardsOf(h, 'cv-canvas'), ...boardsOf(await open('widths'), 'wt-canvas')]) {
      expect(board.files?.length, board.id).toBeGreaterThan(1)
      for (const f of board.files ?? []) {
        const { bytes } = await h.readFile(f as never, { as: 'picture' })
        expect(webpWidth(bytes), `${board.id} ${f.w}`).toBe(f.w)
      }
    }
    expect(boardsOf(await open('widths'), 'wt-canvas')[0].files?.map((f) => f.w)).toEqual(WIDTHS)
    await expect(picture('missing.webp')).rejects.toMatchObject({ code: 'not_found' })
    await expect(picture('too-big.webp')).rejects.toMatchObject({ code: 'too_big' })
    await expect(picture('torn.webp')).rejects.toMatchObject({ code: 'bad_answer' })
    // One page, that begins at the screen it is the page of.
    for (const step of ['cart', 'addr', 'pay', 'done']) {
      expect(files7[`${step}.html`].bytes.toString()).toContain(`<html lang="en" data-step="${step}">`)
    }
  })

  it('selects, points, plays and goes where a link of the page says', async () => {
    const h = await open('checkout')
    await h.press('cv-canvas', 'pay', 0.5, 0.25)
    expect(h.prop('cv-canvas', 'selected')).toBe('pay')
    await h.press('cv-note')
    expect(h.prop('cv-canvas', 'mode')).toBe('point')
    await h.press('cv-canvas', 'pay', 0.3, 0.6)
    expect(h.prop('cv-canvas', 'pins')).toContainEqual({ id: 'a1', board: 'pay', x: 0.3, y: 0.6, n: 5 })

    await h.press('cv-play')
    expect(h.prop('cv-canvas', 'playing')).toEqual({
      board: 'pay',
      src: { fn: 'catalog7::file', payload: { path: 'pay.html' } },
    })
    await h.pageSays('cv-canvas', 'ready')
    await h.link('cv-canvas', 'kept.html')
    expect(h.prop('cv-canvas', 'playing') ?? null).toBeNull()
    expect(h.prop('cv-canvas', 'view')).toEqual({ boards: ['kept'] })
    // A screen with no page has no Play.
    expect(h.findAll('cv-play')).toEqual([])
    expect(last(h, 'cv')).toMatch(/^link kept\.html/)

    await h.play('cv-canvas', 'addr')
    expect(last(h, 'cv')).toMatch(/^play addr/)
    expect(h.prop('cv-canvas', 'playing')).toMatchObject({ board: 'addr' })
  })

  it('shows a part of both pictures, another, and all of them again', async () => {
    const h = await open('compare')
    expect(h.prop('cp-region', 'region')).toEqual([0, 0.2, 1, 0.3])
    await h.press('cp-near')
    expect(h.prop('cp-region', 'region')).toEqual([0.4, 0.2, 0.6, 0.15])
    await h.press('cp-whole')
    expect(h.prop('cp-region', 'region') ?? null).toBeNull()
    await h.press('cp-part')
    expect(h.prop('cp-region', 'region')).toEqual([0, 0.2, 1, 0.3])
  })

  it('holds two hundred screens, in 25 groups with a name', async () => {
    const h = await open('table')
    expect(boardsOf(h, 'tb-canvas')).toHaveLength(200)
    expect(h.prop('tb-canvas', 'labels')).toHaveLength(25)
    await h.select('tb-canvas', 'g3')
    expect(h.prop('tb-canvas', 'selected')).toEqual(Array.from({ length: 8 }, (_, i) => `g3-${i}`))
    expect(await h.arrow('tb-canvas', 'right')).toBe('g4-0')
  })

  it('plays what its params say, and tells what the page told', async () => {
    const h = await open('playing', { board: 'fold', page: { w: 700, h: 725 } })
    expect(h.prop('pl-canvas', 'playing')).toMatchObject({ board: 'fold', page: { w: 700, h: 725 } })
    await h.link('pl-canvas', 'report?w=700&x=10&y=12')
    expect(last(h, 'pl')).toBe('link report?w=700&x=10&y=12')
    await h.escape('pl-canvas')
    await expect(h.pageSays('pl-canvas', 'ready')).rejects.toThrow(/no page plays/)
    const gone = await open('playing', { path: 'missing.html' })
    expect(gone.prop('pl-canvas', 'playing')).toMatchObject({ src: { payload: { path: 'missing.html' } } })
  })

  it('gives a page the width of a device, and says where a handle was let go', async () => {
    const h = await open('size')
    await h.press('sz-computer')
    expect(h.prop('sz-page', 'page')).toMatchObject({ w: 1440, h: 900 })
    await h.resize('sz-page', 860, { scale: 0.5 })
    expect(last(h, 'sz')).toBe('end 851 882 · 851 × 882 at 0.5')
  })

  it('puts files out, or says why not', async () => {
    const h = await open('out')
    const codes: Record<string, string> = {}
    for (const id of ['image', 'html', 'drawn', 'twice', 'share', 'save', 'missing', 'big', 'torn', 'kind']) {
      await h.press(`ot-${id}`)
      codes[id] = last(h, 'ot').replace(`${id} `, '')
    }
    expect(codes).toEqual({
      ...{ image: 'ok', html: 'ok', drawn: 'ok', twice: 'ok', share: 'ok', save: 'ok' },
      ...{ missing: 'not_found', big: 'too_big', torn: 'bad_answer', kind: 'unsupported' },
    })
    expect(h.clipboardFiles.map((f) => f.as)).toEqual(['image', 'text', 'image', 'text'])
    const w = await host()
    await w.mountWidget('canvas')
    await w.press('wc-copy')
    expect(last(w, 'wc')).toBe('forbidden')
  })
})

/** The width of a WebP in px, from its header (lossy, lossless or extended). */
function webpWidth(bytes: Uint8Array): number {
  const b = Buffer.from(bytes)
  const kind = b.toString('latin1', 12, 16)
  if (kind === 'VP8X') return 1 + b.readUIntLE(24, 3)
  if (kind === 'VP8L') return 1 + (b.readUInt16LE(21) & 0x3fff)
  return b.readUInt16LE(26) & 0x3fff
}

describe('examples/catalog8', () => {
  type Named = { name: string }
  const catalog = JSON.parse(readFileSync(join(pkg, 'catalog.json'), 'utf8'))
  const NEW = ['Ring', 'Road', 'Tiles', 'Spine']
  /** What catalogue 8 gave the types that were there. */
  const GIVEN: Record<string, string[]> = {
    Blocks: ['hue', 'selected', 'side', 'on select'],
    Meter: ['states'],
    Timeline: ['months'],
    Chart: ['cone', 'marks', 'endLabels', 'yLabels', 'ticks', 'highlight', 'values'],
    HeatGrid: ['cell', 'ink'],
    Lanes: ['marks', 'folded'],
    Pin: ['size'],
    Sentence: ['on change'],
  }
  const out = join(pkg, 'examples/catalog8/dist/catalog8.js')
  let source = ''
  beforeAll(async () => {
    const r = await buildNativeUi({
      entry: join(pkg, 'examples/catalog8/src/app.tsx'),
      outfile: out,
      ns: 'catalog8',
      shortChildren: true,
    })
    expect(r.warnings).toEqual([])
    expect(r.ready?.catalog).toBe(8)
    expect(r.widgets.map((w) => w.id)).toEqual(['far', 'lands', 'milestone', 'done'])
    source = readFileSync(out, 'utf8')
  })
  const host = (options: Partial<TestHostOptions> = {}) =>
    createTestHost({ bundle: source, ns: 'catalog8', calls: calls8, now: NOW8, ...options })
  const open = async (page: string, options: Partial<TestHostOptions> = {}) => {
    const h = await host(options)
    await h.mount('root', { now: NOW8 })
    await h.press(`open-${page}`)
    return h
  }
  const pagesOf = async () => {
    const root = await host()
    await root.mount('root')
    return root.findAll({ type: 'Button' }).map((b) => String(b.props?.testTag).replace('open-', ''))
  }

  it('opens every page, compact and wide, and its widgets at each size, without a warning or a violation', async () => {
    const clean = (h: TestHost, name: string) => {
      expect(h.violations, name).toEqual([])
      const said = h.logs.filter((l) => l.level === 'warn' || l.level === 'error')
      expect(said, name).toEqual([])
      h.dispose()
    }
    const pages = await pagesOf()
    expect(pages).toHaveLength(21)
    for (const page of pages) {
      for (const windowClass of ['compact', 'wide'] as const) clean(await open(page, { env: { windowClass } }), page)
    }
    const sizes = { far: ['S', 'M', 'L'], lands: ['M', 'L', 'XL'], milestone: ['S', 'M'], done: ['M'] } as const
    for (const [id, all] of Object.entries(sizes)) {
      for (const size of all) {
        const h = await host()
        await h.mountWidget(id, { now: NOW8 }, { size, w: 360, h: 160 })
        clean(h, `${id} ${size}`)
      }
    }
  })

  it('uses every type, prop and event catalogue 8 added', async () => {
    const used = new Map<string, Set<string>>()
    for (const page of await pagesOf()) {
      const h = await open(page)
      for (const act of h.findAll({ type: 'Chip' })) await h.press(String(act.props?.testTag))
      for (const type of [...NEW, ...Object.keys(GIVEN)]) {
        for (const node of h.findAll({ type }, { templates: true })) {
          const props = used.get(type) ?? new Set()
          used.set(type, props)
          const { events, ...rest } = node.props ?? {}
          for (const name of [...Object.keys(rest), ...((events as string[]) ?? []).map((e) => `on ${e}`)])
            props.add(name)
        }
      }
      h.dispose()
    }
    for (const [name, given] of Object.entries(GIVEN))
      expect(
        given.filter((p) => !used.get(name)?.has(p)),
        name,
      ).toEqual([])
    for (const { name, props, events } of catalog.types.filter((t: Named) => NEW.includes(t.name))) {
      const all = [...props.map((p: Named) => p.name), ...events.map((e: string) => `on ${e}`)]
      expect(
        all.filter((p: string) => !used.get(name)?.has(p)),
        name,
      ).toEqual([])
    }
  })

  it('arranges its pulse as the boards do: five in a row on a computer, two on a phone', async () => {
    const h = await open('pulse', { env: { windowClass: 'wide' } })
    const rows = (width: number) => {
      const lines = new Map<number, string[]>()
      for (const t of h.tiles('pulse', width, { heights: Object.fromEntries(['you', 'work'].map((id) => [id, 200])) }))
        lines.set(t.y, [...(lines.get(t.y) ?? []), t.id])
      return [...lines.values()]
    }
    expect(rows(1320)).toEqual([
      ['you', 'work'],
      ['webhooks', 'billing', 'mobile', 'search', 'docs'],
      ['news', 'week'],
    ])
    expect(rows(361)).toEqual([
      ['you'],
      ['webhooks', 'billing'],
      ['mobile', 'search'],
      ['docs'],
      ['work'],
      ['news'],
      ['week'],
    ])
  })

  it('answers the question, and says when it lands with more people and with fewer', async () => {
    const h = await open('project')
    const said = () =>
      (h.prop('say', 'parts') as (string | { text: string })[]).map((p) => (typeof p === 'string' ? p : p.text))
    expect(said().join(' ')).toBe('With 4 agents it lands on Jan 9 , 4 days late .')
    await h.step('say', 'agents', 1)
    expect(said().join(' ')).toBe('With 5 agents it lands on Jan 5 , on the day .')
    await h.step('say', 'agents', 1)
    await expect(h.step('say', 'agents', 1)).rejects.toThrow('goes no higher')
    expect((h.prop('landing', 'marks') as { label?: string }[])[1].label).toBe('Jan 3')
    await h.press('answer-30')
    expect(h.requests.at(-1)?.args).toMatchObject({ payload: { ticket: 'KAN-58', answer: '30 days' } })
    expect(h.findAll('answer-30')).toHaveLength(1)
    expect(h.prop('ask-KAN-58', 'tone')).toBe('default')
    // An arc picked says its own count in the middle.
    await h.select('project-ring', 'sp')
    expect(h.find('project-ring').props).toMatchObject({ text: '7', unit: '/12', selected: 'sp' })
    await h.select('project-ring', null)
    expect(h.prop('project-ring', 'text')).toBe('55')
  })

  it('answers what a file can hold, as a host reads it from fixtures.json', () => {
    expect(JSON.parse(JSON.stringify({ now: NOW8, answers: answers8 }))).toEqual({ now: NOW8, answers: answers8 })
  })
})
