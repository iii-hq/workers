// @vitest-environment jsdom
/**
 * A widget in its cell (catalogue 4, widget.v1): the host mounts it with a surface, changes the cell and the
 * params in place, draws the Widget's frame and header, cuts a Scroll, fits a List, and opens the page a tap
 * names (Back comes back to the widget).
 */
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { WebHost } from '../src/host/host'
import { bundleOf, createInlineVm, settle } from './helpers'
import { type Rendered, renderApp } from './render-helpers'

const APP = `
import {
  createEffect, createList, defineApp, defineWidget, For, iii, List, Page, param, Row, Scroll, Stat, Text, useWidget,
  Widget,
} from '@iii-dev/native-ui'

const load = defineWidget({
  title: 'Load',
  icon: 'gauge',
  sizes: ['S', 'M', 'L'],
  params: {
    metrics: param.many(['cpu', 'ram', 'gpu'], { label: 'Metrics', default: ['cpu', 'ram'], max: { S: 1, M: 2, L: 3 } }),
    rows: param.number({ label: 'Rows', min: 0, max: 20, default: 8 }),
  },
  view: () => {
    const w = useWidget<typeof load>()
    const rows = createList<{ key: string; name: string }>({ key: 'key' })
    iii.on('test::on-ask', {}, () => {
      iii.ui.confirm({ title: 'Clear it?', confirm: 'Clear' }).catch(() => {})
      iii.ui.actionMenu(null, { actions: [{ label: 'Clear' }] }).catch(() => {})
      iii.ui.prompt({ title: 'A name', confirm: 'Save' }).catch(() => {})
      iii.openUrl('https://acme.test/load').catch(() => {})
      iii.share({ text: '42 %' }).catch(() => {})
      iii.saveFile({ data: 'NDI=', mime: 'text/plain', filename: 'load.txt' }).catch(() => {})
    })
    createEffect(() => rows.set(Array.from({ length: w.params().rows }, (_, i) => ({ key: 'r' + i, name: 'Row ' + i }))))
    return (
      <Widget subtitle={w.size() + ' ' + w.box().w} badge={String(w.params().rows)} tone="attention" open="detail" openParams={{ from: 'widget' }} testTag="load">
        <Row gap={8} testTag="stats">
          <For each={w.params().metrics.slice(0, w.max('metrics'))}>{(m) => <Stat label={m} value="42" unit="%" />}</For>
        </Row>
        <Scroll testTag="scroll"><Text>cut</Text></Scroll>
        <List source={rows} fit gap={6} testTag="list" templates={[(row) => <Text>{row.name}</Text>]} />
      </Widget>
    )
  },
})

defineApp({
  catalog: 3,
  pages: { root: () => <Page title="Machine" />, detail: () => <Page title="Detail" testTag="detail" /> },
  widgets: { load },
})
`

let r: Rendered | null = null
afterEach(() => {
  r?.unmount()
  r = null
  vi.restoreAllMocks()
})

const toVm = (host: WebHost) => host.wire.filter((w) => w.dir === 'toVm').flatMap((w) => JSON.parse(w.text))

describe('a widget in its cell', () => {
  // The cell is the Home's; the script hears of the body, what the frame and its header leave.
  it('mounts with a surface, and draws the frame, the header and the body in the cell', async () => {
    r = await renderApp(APP, { widget: { id: 'load' } })
    const { host } = r
    expect(host.getState().deck).toEqual([])
    expect(host.getState().widget).toMatchObject({ inst: 1, size: 'M', w: 352, h: 170, params: {} })
    expect(toVm(host)).toContainEqual([6, 1, 'load', {}, { kind: 'widget', size: 'M', w: 320, h: 112 }])
    const cell = r.container.querySelector<HTMLElement>('.nui-widget-cell')!
    expect(cell.style.width).toBe('352px')
    expect(cell.style.height).toBe('170px')
    const widget = r.byTag('load')
    expect(widget.className).toContain('nui-widget')
    expect(widget.querySelector('.nui-widget-titles')?.textContent).toBe('LoadM 320')
    expect(widget.querySelector('.nui-widget-badge')?.textContent).toBe('8')
    expect(widget.style.borderColor).toContain('--nui-attention')
    expect(r.byTag('stats').children).toHaveLength(2)
    // A Scroll in a widget is a plain column, cut.
    expect(r.byTag('scroll').className).toContain('nui-widget-cut')
    expect(r.byTag('scroll').className).not.toContain('nui-scroll')
  })

  it('changes the cell and the params in place', async () => {
    r = await renderApp(APP, { widget: { id: 'load', size: 'S', params: { metrics: ['gpu', 'cpu'] } } })
    const { host } = r
    const root = host.getState().roots.get(1)
    expect(r.byTag('stats').children).toHaveLength(1)
    await act(async () => host.resizeWidget('L'))
    await r.settle()
    expect(toVm(host)).toContainEqual([10, 1, { size: 'L', w: 320, h: 294 }])
    expect(host.getState().roots.get(1)).toBe(root)
    expect(r.byTag('stats').children).toHaveLength(2)
    expect(r.container.querySelector<HTMLElement>('.nui-widget-cell')!.style.height).toBe('352px')
    await act(async () => host.setWidgetParams({ metrics: ['ram', 'gpu', 'cpu'], rows: 3 }))
    await r.settle()
    expect(toVm(host)).toContainEqual([11, 1, { metrics: ['ram', 'gpu', 'cpu'], rows: 3 }])
    expect(host.getState().roots.get(1)).toBe(root)
    expect(r.byTag('stats').children).toHaveLength(3)
    expect(r.byTag('load').querySelector('.nui-widget-badge')?.textContent).toBe('3')
  })

  it('opens its page on a tap, and Back comes back to the widget', async () => {
    r = await renderApp(APP, { widget: { id: 'load' } })
    await act(async () => r!.byTag('load').click())
    await r.settle()
    expect(r.host.getState().deck).toMatchObject([
      { inst: 2, name: 'detail', params: { from: 'widget' }, pushed: true },
    ])
    expect(r.byTag('detail')).toBeTruthy()
    expect(r.container.querySelector('.nui-widget-cell')).toBeNull()
    await act(async () => r!.host.back())
    await r.settle()
    expect(r.host.getState().deck).toEqual([])
    expect(toVm(r.host)).toContainEqual([7, 2])
    expect(r.byTag('load')).toBeTruthy()
  })

  it('refuses a question at once, as the iii app does', async () => {
    let ask = (_event: null) => {}
    const observers = { 'test::on-ask': (emit: typeof ask) => void (ask = emit) }
    r = await renderApp(APP, { widget: { id: 'load' }, observers })
    await act(async () => ask(null))
    await r.settle()
    expect(r.host.getState().dialog).toBeNull()
    expect(toVm(r.host).filter(([kind, , ok, error]) => kind === 8 && !ok && error.code === 'forbidden')).toHaveLength(
      6,
    )
  })

  it('fits the List: the rows that fit, then "+N more"', async () => {
    // jsdom lays nothing out: a 100 px box, rows 30 px apart.
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      const row = this.dataset.rowIndex
      const bottom = row !== undefined ? 30 * (Number(row) + 1) : 100
      return { top: 0, bottom, left: 0, right: 100, width: 100, height: bottom, x: 0, y: 0, toJSON: () => ({}) }
    })
    r = await renderApp(APP, { widget: { id: 'load' } })
    const list = r.byTag('list')
    expect(list.className).toContain('nui-list-fit')
    // 100 px less the "+N more" line (18) and the gap (6) leave 76: two rows.
    expect(list.querySelectorAll('[data-row-index]')).toHaveLength(2)
    expect(list.querySelector('.nui-list-more')?.textContent).toBe('+6 more')
    await act(async () => r!.host.setWidgetParams({ rows: 3 }))
    await r.settle()
    expect(list.querySelectorAll('[data-row-index]')).toHaveLength(3)
    expect(list.querySelector('.nui-list-more')).toBeNull()
  })

  it('fails when the bundle declares no such widget', async () => {
    const host = new WebHost({
      bundle: await bundleOf(APP),
      ns: 'test',
      vm: createInlineVm,
      watchdogMs: 0,
      widget: { id: 'nope' },
    })
    host.start()
    await settle()
    expect(host.getState().failure).toEqual({ kind: 'load', message: 'This bundle declares no widget "nope"' })
    host.dispose()
  })
})
