import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { buildNativeUi } from '../src/build.mjs'
import { createTestHost } from '../src/testing/index.mjs'
import { fixture, opsSince } from './helpers'

async function host() {
  return createTestHost({ bundle: await fixture('home-widgets') })
}

describe('widget declarations', () => {
  it('go in ready, checked and filled in, the sizes in S M L XL order', async () => {
    const h = await host()
    const widgets = (h.ready as unknown as { widgets: Record<string, unknown>[] }).widgets
    expect(widgets.map((w) => w.id)).toEqual(['machine', 'notes', 'bare'])
    const machine = widgets[0]
    expect(machine).toMatchObject({
      title: 'Machine',
      icon: 'cpu',
      blurb: 'CPU, memory, temperature, GPU and network',
      sizes: ['S', 'M', 'L', 'XL'],
      size: 'M',
      catalog: 4,
    })
    expect(machine.params).toEqual([
      {
        key: 'metrics',
        kind: 'many',
        label: 'Metrics',
        default: ['cpu', 'ram', 'temp', 'net'],
        options: [
          { value: 'cpu', label: 'CPU', icon: 'cpu' },
          { value: 'ram', label: 'Memory', icon: 'memory-stick' },
          { value: 'temp', label: 'Temperature', icon: 'thermometer' },
          { value: 'gpu', label: 'GPU' },
          { value: 'net', label: 'Network' },
          { value: 'space', label: 'Space' },
        ],
        max: { S: 1, M: 4, L: 6 },
      },
      {
        key: 'window',
        kind: 'one',
        label: 'History',
        default: '15m',
        options: ['1m', '15m', '1h', '24h'].map((v) => ({ value: v, label: v })),
      },
      { key: 'volume', kind: 'from', label: 'Volume', default: '', fn: 'demo::volumes', when: { metrics: 'space' } },
      {
        key: 'layout',
        kind: 'one',
        label: 'Layout',
        default: 'tiles',
        sizes: ['L', 'XL'],
        options: ['tiles', 'grid'].map((v) => ({ value: v, label: v })),
      },
      { key: 'columns', kind: 'number', label: 'Columns', default: 2, when: { layout: 'grid' }, min: 2, max: 4 },
    ])
    // Without M, a widget is added at its first size; the app's own catalog stays the pages'.
    expect(widgets[1]).toMatchObject({ sizes: ['S', 'L'], size: 'S' })
    expect(h.ready.catalog).toBe(3)
  })

  it('stay out of ready when the app has none', async () => {
    const h = await createTestHost({ bundle: await fixture('tree') })
    expect('widgets' in (h.ready as object)).toBe(false)
  })
})

describe("a widget's form", () => {
  it('shows a parameter with sizes only at those sizes, and what its when names only while that shows', async () => {
    const h = await host()
    expect(h.widgetForm('machine', 'M')).toEqual(['metrics', 'window'])
    expect(h.widgetForm('machine', 'L')).toEqual(['metrics', 'window', 'layout'])
    expect(h.widgetForm('machine', 'XL', { layout: 'grid', metrics: ['space'] })).toEqual([
      'metrics',
      'window',
      'volume',
      'layout',
      'columns',
    ])
    // layout is hidden at M and keeps grid: columns, which follows it, hides with it.
    expect(h.widgetForm('machine', 'M', { layout: 'grid' })).toEqual(['metrics', 'window'])
    expect(() => h.widgetForm('notes', 'M')).toThrow('widget "notes" has no size M (its sizes: S L)')
    expect(() => h.widgetForm('nope', 'M')).toThrow('declares no widget "nope"')
  })

  it('leaves a hidden parameter its value: the view still gets it', async () => {
    const h = await host()
    const inst = await h.mountWidget('machine', { layout: 'grid' }, { size: 'M', w: 358, h: 120 })
    await h.setWidgetParams(inst, { layout: 'grid', columns: 3 })
    expect(h.widgetForm('machine', 'M', { layout: 'grid', columns: 3 })).toEqual(['metrics', 'window'])
    expect(h.tree(inst)!.props?.title).toBe('grid × 3')
  })
})

describe('a mounted widget', () => {
  it('renders its Widget root with the defaults and the size it was mounted at', async () => {
    const h = await host()
    const inst = await h.mountWidget('machine', {}, { size: 'M', w: 358, h: 120 })
    const root = h.tree(inst)!
    expect(root.type).toBe('Widget')
    expect(root.props).toMatchObject({ subtitle: '15m · M', badge: '358', open: 'root' })
    expect(root.slots?.body?.[0].slots?.children?.map((n) => n.props?.label)).toEqual(['cpu', 'ram', 'temp', 'net'])
    expect(h.errors).toEqual([])
  })

  it('changes size in place on surface: same root, the per-size limit', async () => {
    const h = await host()
    const inst = await h.mountWidget('machine', {}, { size: 'M', w: 358, h: 120 })
    const rootId = h.roots.get(inst)
    await h.resizeWidget(inst, { size: 'S', w: 170, h: 120 })
    expect(h.roots.get(inst)).toBe(rootId)
    const root = h.tree(inst)!
    expect(root.props).toMatchObject({ subtitle: '15m · S', badge: '170' })
    expect(root.slots?.body?.[0].slots?.children?.map((n) => n.props?.label)).toEqual(['cpu'])
    // XL has no limit of its own: it takes L's.
    await h.resizeWidget(inst, { size: 'XL', w: 740, h: 280 })
    expect(h.tree(inst)!.slots?.body?.[0].slots?.children).toHaveLength(4)
  })

  it('takes new params in place, keeping only what fits the declaration', async () => {
    const h = await host()
    const inst = await h.mountWidget('machine', { metrics: ['gpu'], window: '1h' })
    const rootId = h.roots.get(inst)
    expect(h.tree(inst)!.props?.subtitle).toBe('1h · M')
    await h.setWidgetParams(inst, { metrics: ['net', 'nope', 'net', 'cpu'], window: 'forever', extra: 1 })
    expect(h.roots.get(inst)).toBe(rootId)
    const root = h.tree(inst)!
    expect(root.props?.subtitle).toBe('15m · M')
    expect(root.slots?.body?.[0].slots?.children?.map((n) => n.props?.label)).toEqual(['net', 'cpu'])
  })

  it('clamps numbers, keeps toggles and fits a List with no scrolling', async () => {
    const h = await host()
    const inst = await h.mountWidget('notes', { count: 42, pinned: false }, { size: 'L', w: 358, h: 300 })
    const root = h.tree(inst)!
    expect(root.props?.title).toBeUndefined()
    expect(h.find('notes').props?.fit).toBe(true)
    expect(h.items('notes')).toHaveLength(9)
    await h.setWidgetParams(inst, { count: 2, pinned: true })
    expect(h.tree(inst)!.props?.title).toBe('Pinned')
  })

  it('goes on unmount, and several mount side by side', async () => {
    const h = await host()
    const a = await h.mountWidget('machine', { metrics: ['cpu'] })
    const b = await h.mountWidget('machine', { metrics: ['gpu'] }, { size: 'S', w: 170, h: 120 })
    expect(h.tree(a)!.slots?.body?.[0].slots?.children?.[0].props?.label).toBe('cpu')
    expect(h.tree(b)!.slots?.body?.[0].slots?.children?.[0].props?.label).toBe('gpu')
    const from = h.messages.length
    await h.unmountWidget(a)
    expect(h.tree(a)).toBeNull()
    expect(opsSince(h, from).some((e) => e[0] === 6)).toBe(true) // destroy
    expect(h.tree(b)).not.toBeNull()
  })

  it('reports an undeclared widget, and warns about a root that is not a Widget', async () => {
    const h = await createTestHost({ bundle: await fixture('home-widgets'), strict: false })
    await h.mountWidget('nope')
    expect(h.errors.map((e) => e.message)).toContain('the host mounted widget "nope", which defineApp did not declare')
    await h.mountWidget('bare', {}, { size: 'S', w: 170, h: 120 })
    expect(h.logs.some((l) => l.level === 'warn' && l.message.includes('renders a Widget as its root'))).toBe(true)
  })

  it('leaves pages as they were', async () => {
    const h = await host()
    const page = await h.mount('root')
    expect(h.tree(page)!.type).toBe('Page')
  })
})

describe('invalid widgets fail the build', () => {
  const cases: [string, string, RegExp][] = [
    ['a bad id', "widgets: { 'Bad Id': w() }", /the id must match/],
    ['no size', 'widgets: { a: w({ sizes: [] }) }', /need at least one of S, M, L, XL/],
    ['an unknown size', "widgets: { a: w({ sizes: ['XXL'] }) }", /unknown size "XXL"/],
    ['a default size it lacks', "widgets: { a: w({ sizes: ['S'], size: 'L' }) }", /"L" is not one of its sizes/],
    [
      'a when on an unknown key',
      "widgets: { a: w({ params: { x: param.toggle({ label: 'X', when: { y: true } }) } }) }",
      /names "y", not another parameter/,
    ],
    [
      'sizes it does not offer',
      "widgets: { a: w({ sizes: ['S', 'M'], params: { x: param.toggle({ label: 'X', sizes: ['M', 'L'] }) } }) }",
      /param "x" sizes: "L" is not one of the widget's sizes \(S M\)/,
    ],
    [
      'no sizes',
      "widgets: { a: w({ params: { x: param.toggle({ label: 'X', sizes: [] }) } }) }",
      /param "x" sizes: must be a non-empty list of the widget's sizes \(S\)/,
    ],
    [
      'sizes out of order',
      "widgets: { a: w({ sizes: ['S', 'M', 'L'], params: { x: param.toggle({ label: 'X', sizes: ['L', 'M'] }) } }) }",
      /param "x" sizes: must be in S M L XL order: M L, not L M/,
    ],
    [
      'a size twice',
      "widgets: { a: w({ sizes: ['S', 'M'], params: { x: param.toggle({ label: 'X', sizes: ['M', 'M'] }) } }) }",
      /param "x" sizes: repeat "M"/,
    ],
    [
      'a when that loops',
      "widgets: { a: w({ params: { x: param.toggle({ label: 'X', when: { y: true } }), y: param.toggle({ label: 'Y', when: { x: true } }) } }) }",
      /param "x" when: leads back to this parameter \(a loop\)/,
    ],
    [
      'a from of another namespace',
      "widgets: { a: w({ params: { x: param.from('other::list', { label: 'X' }) } }) }",
      /fn must be a function of demo/,
    ],
    [
      'a one default that is no option',
      "widgets: { a: w({ params: { x: param.one(['a'], { label: 'X', default: 'b' }) } }) }",
      /default "b" is not an option/,
    ],
  ]
  for (const [name, widgets, error] of cases) {
    it(name, async () => {
      const dir = mkdtempSync(join(tmpdir(), 'native-ui-widgets-'))
      try {
        const entry = join(dir, 'app.tsx')
        writeFileSync(
          entry,
          [
            "import { defineApp, defineWidget, param, Text, Widget } from '@iii-dev/native-ui'",
            'const w = (o = {}) => defineWidget({ title: "A", icon: "box", sizes: ["S"], view: () => <Widget />, ...o })',
            `defineApp({ pages: { root: () => <Text>hi</Text> }, ${widgets} })`,
          ].join('\n'),
        )
        await expect(buildNativeUi({ entry, outfile: join(dir, 'app.js'), ns: 'demo' })).rejects.toThrow(error)
      } finally {
        rmSync(dir, { recursive: true, force: true })
      }
    })
  }
})

describe('the build', () => {
  it('writes the declarations next to the bundle, for the descriptor', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'native-ui-widgets-'))
    try {
      const outfile = join(dir, 'native.js')
      const result = await buildNativeUi({
        entry: join(import.meta.dirname, 'fixtures/home-widgets.tsx'),
        outfile,
        ns: 'demo',
      })
      const written = JSON.parse(readFileSync(join(dir, 'native.widgets.json'), 'utf8'))
      expect(written.map((w: { id: string }) => w.id)).toEqual(['machine', 'notes', 'bare'])
      expect(result.widgets).toEqual(written)
      expect(result.widgetsFile).toBe(join(dir, 'native.widgets.json'))
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})

describe('a question from a widget', () => {
  it('is refused at once, whatever the catalogue: Home draws none, and one that waited would come up later', async () => {
    const ui = { confirm: () => true, actionMenu: () => 0, prompt: () => 'Shopping' }
    const h = await createTestHost({ bundle: await fixture('home-widgets'), ui })
    expect(h.ready.catalog).toBe(3)
    await h.mountWidget('notes', {}, { size: 'L', w: 358, h: 358 })
    await h.emitObserved('demo::on-ask', null)
    expect(h.prop('pad', 'subtitle')).toBe(Array(6).fill('forbidden').join(', '))
    expect([h.dialogs, h.menus, h.opened, h.shared, h.saved]).toEqual([[], [], [], [], []])
    // With a page open there is where to draw it, there or when the person goes back to it.
    await h.mount('root')
    await h.emitObserved('demo::on-ask', null)
    expect(h.prop('pad', 'subtitle')).toMatch(/^true, 0, Shopping, /)
    expect(h.prop('pad', 'subtitle')).not.toContain('forbidden')
  })

  it('is any question of an app with no page open, whatever is on screen', async () => {
    const h = await createTestHost({ bundle: await fixture('home-widgets'), ui: { confirm: () => true } })
    await h.emitObserved('demo::on-late', null)
    const page = await h.mount('root')
    await h.emitObserved('demo::on-late', null)
    await h.unmount(page)
    await h.emitObserved('demo::on-late', null)
    expect(h.clipboard).toEqual(['forbidden', 'true', 'forbidden'])
    expect(h.dialogs).toHaveLength(1)
  })
})
