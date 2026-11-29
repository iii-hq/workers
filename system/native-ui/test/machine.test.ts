/**
 * The Machine widget in the test host: its declaration in ready and its
 * form, what it reads and observes, each size, each layout at L and XL,
 * the chart parameter, the GPU parameter, a sample moving it, the
 * parameters changing in place, a machine without a GPU, the app going to
 * the background, and a worker that fails.
 */
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, inject, it } from 'vitest'

type Json = Record<string, any>
type Size = 'S' | 'M' | 'L' | 'XL'

const STEP = 10_000
const END = Math.floor(Date.now() / STEP) * STEP
const BOX: Record<Size, { w: number; h: number }> = {
  S: { w: 170, h: 170 },
  M: { w: 352, h: 170 },
  L: { w: 352, h: 352 },
  XL: { w: 716, h: 352 },
}

/** Every series this machine has, 90 points of 10 s; the worker answers only those asked. */
function all(points: number, gpu: boolean): Record<string, (number | null)[]> {
  const flat = (v: number) => Array.from({ length: points }, () => v)
  const ramp = (from: number, by: number) => Array.from({ length: points }, (_, i) => from + i * by)
  return {
    cpu: ramp(10, 0.5),
    ram: flat(50),
    swap: flat(0),
    load: flat(1.5),
    temp: flat(60),
    ...(gpu ? { gpu: ramp(5, 0.1), vram: flat(12), 'gpu:card2': flat(3), 'vram:card2': flat(40) } : {}),
    'disk.read': flat(8_900),
    'disk.write': flat(1_000),
    'net.rx': flat(10_000),
    'net.tx': flat(2_000),
    space: flat(51),
    'space:/': flat(51),
    'space:/data': flat(95),
  }
}

interface Started {
  host: TestHost
  inst: number
  histories: Json[]
}

async function start(
  options: {
    size?: Size
    params?: Json
    gpu?: boolean
    failHistory?: boolean
    series?: Record<string, (number | null)[]>
  } = {},
): Promise<Started> {
  const histories: Json[] = []
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'system',
    catalog: 4,
    calls: {
      'system::snapshot': {
        at: END,
        host: { name: 'workstation', os: 'Ubuntu', kernel: '7.0', arch: 'x86_64', uptime_s: 60 },
        cpu: { model: 'Ryzen', threads: 16, usage: 20, mhz: null, load: [1, 1, 1] },
        memory: { total: 1, used: 0, available: 1, swap_total: 0, swap_used: 0 },
        temps: [{ id: 'cpu', label: 'CPU (Tctl)', c: 60, max: 95 }],
        gpus: [],
        disks: [],
        volumes: [],
        net: [],
        net_virtual: [],
      },
      'system::history': (payload) => {
        const { series, window } = payload as { series: string[]; window: string }
        histories.push(payload as Json)
        if (options.failHistory) throw new Error('the worker is away')
        const [step, points] = ({ '1m': [1, 60], '15m': [10, 90], '1h': [60, 60], '24h': [900, 96] } as const)[
          window as '15m'
        ] ?? [10, 90]
        const have = { ...all(points, options.gpu ?? true), ...(options.series ?? {}) }
        return {
          window,
          step_s: step,
          end_at: END,
          series: Object.fromEntries(series.filter((k) => k in have).map((k) => [k, have[k]])),
        }
      },
    },
  })
  const size = options.size ?? 'M'
  const inst = await host.mountWidget('machine', options.params ?? {}, { size, ...BOX[size] })
  await host.settle()
  return { host, inst, histories }
}

const stats = (host: TestHost) => host.findAll({ type: 'Stat' }).map((s) => s.props?.label)
const visible = (host: TestHost, tag: string) => host.findAll(tag).length > 0 && host.prop(tag, 'visible') !== false
const EIGHT = ['cpu', 'ram', 'temp', 'gpu', 'net', 'disk', 'space', 'load']

describe('the Machine widget', () => {
  it('is declared in ready at catalogue 4, its volumes and GPUs from the worker, while the page stays at 3', async () => {
    const { host } = await start()
    expect(host.ready.catalog).toBe(3)
    const widgets = (host.ready as unknown as { widgets: Json[] }).widgets
    expect(widgets[0].id).toBe('machine')
    expect(widgets[0]).toMatchObject({ title: 'Machine', icon: 'cpu', sizes: ['S', 'M', 'L', 'XL'], catalog: 4 })
    const params = widgets[0].params as Json[]
    expect(params.map((p) => p.key)).toEqual(['metrics', 'window', 'volume', 'gpu', 'chart', 'layout'])
    expect(params[0]).toMatchObject({
      kind: 'many',
      default: ['cpu', 'ram', 'temp', 'gpu', 'net', 'disk'],
      max: { S: 1, M: 2, L: 6, XL: 8 },
    })
    expect(params[2]).toMatchObject({ kind: 'from', fn: 'system::volumes', when: { metrics: 'space' } })
    expect(params[3]).toMatchObject({ kind: 'from', fn: 'system::gpus', when: { metrics: 'gpu' } })
    expect(params[4]).toMatchObject({ kind: 'one', default: 'backdrop' })
    expect((params[4].options as Json[]).map((o) => o.label)).toEqual(['Behind', 'Under', 'None'])
    expect(params[5]).toMatchObject({ kind: 'one', default: 'auto', sizes: ['L', 'XL'] })
    expect((params[5].options as Json[]).map((o) => o.value)).toEqual([
      'auto',
      'chart',
      'grid',
      'highlight',
      'gauges',
      'overlay',
      'list',
    ])
  })

  it('its form offers the layout only at L and XL, the GPU only with GPU picked, the volume only with Space', async () => {
    const { host } = await start()
    expect(host.widgetForm('machine', 'S')).toEqual(['metrics', 'window', 'gpu', 'chart'])
    expect(host.widgetForm('machine', 'M')).toEqual(['metrics', 'window', 'gpu', 'chart'])
    expect(host.widgetForm('machine', 'L')).toEqual(['metrics', 'window', 'gpu', 'chart', 'layout'])
    expect(host.widgetForm('machine', 'XL')).toEqual(['metrics', 'window', 'gpu', 'chart', 'layout'])
    expect(host.widgetForm('machine', 'XL', { metrics: ['cpu', 'space'] })).toEqual([
      'metrics',
      'window',
      'volume',
      'chart',
      'layout',
    ])
  })

  it('observes system::on-sample, then reads 15 minutes of what it shows', async () => {
    const { host, histories } = await start()
    expect([...host.subscriptions.values()].map((s) => s.fn)).toEqual(['system::on-sample'])
    expect(histories).toHaveLength(1)
    expect(histories[0].window).toBe('15m')
    expect([...histories[0].series].sort()).toEqual(
      ['cpu', 'gpu', 'ram', 'temp', 'net.rx', 'net.tx', 'disk.read', 'disk.write'].sort(),
    )
    expect(host.failed).toBeNull()
    expect(host.errors).toEqual([])
  })

  it('M: two Stats with their history behind the value, no subtitle, and a tap opens the System page', async () => {
    const { host } = await start()
    expect(host.prop('machine', 'open')).toBe('root')
    expect(host.prop('machine', 'tone') ?? 'default').toBe('default')
    expect(host.prop('machine', 'subtitle')).toBeUndefined()
    expect(stats(host)).toEqual(['CPU', 'Memory'])
    expect(host.find('machine-cpu').props).toMatchObject({
      value: '55',
      unit: '%',
      icon: 'cpu',
      hue: 'blue',
      chart: 'backdrop',
    })
    expect(host.prop('machine-cpu', 'series')).toHaveLength(90)
    expect(host.prop('machine-cpu', 'detail')).toBeUndefined()
  })

  it('S: one metric, with its history behind the value', async () => {
    const { host } = await start({ size: 'S', params: { metrics: ['ram', 'cpu'] } })
    expect(stats(host)).toEqual(['Memory'])
    expect(host.find('machine-ram').props).toMatchObject({ value: '50', unit: '%', chart: 'backdrop' })
    expect(host.prop('machine-ram', 'series')).toHaveLength(90)
  })

  it('S shows one; L a grid of four; XL the CPU chart with the other metrics as numbers, in place', async () => {
    const { host, inst, histories } = await start({ size: 'S' })
    expect(stats(host)).toEqual(['CPU'])
    await host.resizeWidget(inst, { size: 'L', ...BOX.L })
    await host.settle()
    expect(stats(host)).toEqual(['CPU', 'Memory', 'Temperature', 'GPU'])
    expect(host.prop('machine', 'subtitle')).toBe('Last 15 min')
    expect(host.prop('machine-ram', 'series')).toHaveLength(90)
    await host.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    await host.settle()
    expect(stats(host)).toEqual(['Memory', 'Temperature', 'Network', 'Disk'])
    expect(host.find('machine-net').props).toMatchObject({ value: '12', unit: 'kB/s' })
    expect(host.find('machine-disk').props).toMatchObject({ value: '9.9', unit: 'kB/s' })
    // The numbers beside the chart fill its height, their history behind them.
    expect(host.find('machine-net').props).toMatchObject({ chart: 'backdrop' })
    expect(host.prop('machine-net', 'series')).toHaveLength(90)
    expect(host.prop('machine-chart', 'legend')).toEqual(['CPU 55%', 'GPU 14%'])
    expect(host.prop('machine-chart', 'series')).toHaveLength(2)
    expect(host.prop('machine-chart', 'thresholds')).toEqual([{ value: 85, tone: 'warning', label: '85%' }])
    // Same series: the size changes nothing it reads.
    expect(histories).toHaveLength(1)
  })

  it('a sample moves the numbers and the sparklines, and a busy CPU tints the frame', async () => {
    const { host } = await start({ size: 'L' })
    await host.emitObserved('system::on-sample', { at: END + STEP + 500, values: { cpu: 91, ram: 62.5 } })
    await host.settle()
    expect(host.prop('machine-cpu', 'value')).toBe('91')
    expect(host.prop('machine-ram', 'value')).toBe('63')
    const cpu = host.prop('machine-cpu', 'series') as number[]
    expect(cpu).toHaveLength(90)
    expect(cpu[89]).toBe(91)
    expect(host.prop('machine', 'tone')).toBe('attention')
    await host.emitObserved('system::on-sample', { at: END + STEP + 1_500, values: { cpu: 20 } })
    await host.settle()
    expect(host.prop('machine', 'tone') ?? 'default').toBe('default')
  })

  it('takes new parameters in place: the window and the metrics read again, Space follows its volume', async () => {
    const { host, inst, histories } = await start({ size: 'L' })
    await host.setWidgetParams(inst, { metrics: ['space', 'load'], window: '1h', volume: '/data' })
    await host.settle()
    expect(histories).toHaveLength(2)
    expect(histories[1].window).toBe('1h')
    expect(histories[1].series).toContain('space:/data')
    expect(host.prop('machine', 'subtitle')).toBe('Last 1 h')
    expect(stats(host)).toEqual(['/data', 'Load'])
    expect(host.find('machine-space').props).toMatchObject({ value: '95', unit: '%' })
    expect(host.find('machine-load').props).toMatchObject({ value: '1.50', unit: '' })
    expect(host.prop('machine-space', 'series')).toHaveLength(60)
  })

  it('leaves out what this machine does not report: no GPU, no GPU tile and a CPU-only chart', async () => {
    const { host, inst } = await start({ size: 'L', gpu: false })
    expect(stats(host)).toEqual(['CPU', 'Memory', 'Temperature', 'Network'])
    await host.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    await host.settle()
    expect(stats(host)).toEqual(['Memory', 'Temperature', 'Network', 'Disk'])
    expect(host.prop('machine-chart', 'legend')).toEqual(['CPU 55%'])
    expect(host.prop('machine-chart', 'series')).toHaveLength(90)
  })

  it('stops following while the app is in the background, and reads again when back', async () => {
    const { host, histories } = await start()
    expect(host.subscriptions.size).toBe(1)
    await host.env({ visible: false })
    await host.settle()
    expect(host.subscriptions.size).toBe(0)
    await host.env({ visible: true })
    await host.settle()
    expect(host.subscriptions.size).toBe(1)
    expect(histories).toHaveLength(2)
  })

  it('goes quietly on unmount', async () => {
    const { host, inst } = await start()
    await host.unmountWidget(inst)
    await host.settle()
    expect(host.subscriptions.size).toBe(0)
    expect(host.failed).toBeNull()
  })

  it('a worker that fails before any sample says so in the cell', async () => {
    const { host } = await start({ failHistory: true })
    expect(host.failed).toBeNull()
    expect(host.prop('machine-error', 'text')).toMatch(/^Couldn't read the history: /)
    // The first sample is enough to draw again.
    await host.emitObserved('system::on-sample', { at: END + 1_000, values: { cpu: 30, ram: 40 } })
    await host.settle()
    expect(host.findAll('machine-error')).toHaveLength(0)
    expect(host.prop('machine-cpu', 'value')).toBe('30')
  })
})

describe("the Machine widget's chart, GPU and layouts", () => {
  it('chart: none drops every history, under puts it under the value', async () => {
    const { host, inst } = await start({ params: { chart: 'none' } })
    expect(host.prop('machine-cpu', 'series') ?? null).toBeNull()
    await host.setWidgetParams(inst, { chart: 'under' })
    await host.settle()
    expect(host.prop('machine-cpu', 'chart')).toBe('under')
    expect(host.prop('machine-cpu', 'series')).toHaveLength(90)
  })

  it('the GPU parameter switches the GPU and GPU memory series to that GPU', async () => {
    const { host, inst, histories } = await start({ params: { metrics: ['gpu', 'vram'] } })
    expect(histories[0].series).toEqual(expect.arrayContaining(['gpu', 'vram']))
    expect(host.prop('machine-gpu', 'value')).toBe('14')
    await host.setWidgetParams(inst, { metrics: ['gpu', 'vram'], gpu: 'card2' })
    await host.settle()
    expect(histories).toHaveLength(2)
    expect(histories[1].series).toEqual(expect.arrayContaining(['gpu:card2', 'vram:card2']))
    expect(histories[1].series).not.toContain('gpu')
    expect(host.prop('machine-gpu', 'value')).toBe('3')
    expect(host.prop('machine-vram', 'value')).toBe('40')
    await host.emitObserved('system::on-sample', { at: END + STEP + 500, values: { gpu: 99, 'gpu:card2': 7 } })
    await host.settle()
    expect(host.prop('machine-gpu', 'value')).toBe('7')
  })

  it('Chart and numbers: L the chart and two numbers; XL axes from −15 min to now beside six', async () => {
    const { host, inst } = await start({ size: 'L', params: { layout: 'chart', metrics: EIGHT } })
    expect(host.prop('machine-chart', 'axes') ?? false).toBe(false)
    expect(stats(host)).toEqual(['Memory', 'Temperature'])
    await host.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    await host.settle()
    expect(stats(host)).toEqual(['Memory', 'Temperature', 'Network', 'Disk', 'Space', 'Load'])
    expect(host.prop('machine-chart', 'axes')).toBe(true)
    const labels = host.prop('machine-chart', 'labels') as string[]
    expect(labels).toHaveLength(90)
    expect([labels[0], labels[89]]).toEqual(['−15 min', 'now'])
    expect(host.prop('machine-chart', 'kind')).toBe('area')
  })

  it('Grid: four at L two to a row, six at XL three to a row, each with its peak', async () => {
    const { host, inst } = await start({ size: 'L', params: { layout: 'grid', metrics: EIGHT } })
    expect(stats(host)).toEqual(['CPU', 'Memory', 'Temperature', 'GPU'])
    expect(host.prop('machine-ram', 'detail')).toMatch(/^peak 50% at \d\d:\d\d$/)
    await host.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    await host.settle()
    expect(stats(host)).toEqual(['CPU', 'Memory', 'Temperature', 'GPU', 'Network', 'Disk'])
    const rows = host.findAll({ type: 'Row' }).filter((r) => (r.slots?.children ?? []).some((c) => c.type === 'Stat'))
    expect(rows.map((r) => r.slots?.children.length)).toEqual([3, 3])
  })

  it('a CPU over 85 % says for how long, in its detail and in the highlight', async () => {
    const hot = Array.from({ length: 90 }, (_, i) => (i >= 60 ? 92 : 20))
    const { host, inst } = await start({ size: 'L', params: { layout: 'grid' }, series: { cpu: hot } })
    expect(host.prop('machine-cpu', 'detail')).toBe('5 min over 85%')
    await host.setWidgetParams(inst, { layout: 'highlight' })
    await host.settle()
    expect(host.prop('machine-cpu', 'detail')).toMatch(/^avg 44% · peak 92% at \d\d:\d\d · 5 min over 85%$/)
  })

  it('Highlight: the first metric fills the cell with its average and peak; the others in a row', async () => {
    const { host, inst } = await start({ size: 'L', params: { layout: 'highlight', metrics: EIGHT } })
    expect(host.find('machine-cpu').props).toMatchObject({ value: '55', chart: 'backdrop' })
    expect(host.prop('machine-cpu', 'detail')).toMatch(/^avg 32% · peak 55% at \d\d:\d\d$/)
    expect(host.prop('machine-cpu', 'series')).toHaveLength(90)
    expect(stats(host).slice(1)).toEqual(['Memory', 'Temperature', 'GPU'])
    expect(visible(host, 'machine-axis')).toBe(false)
    await host.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    await host.settle()
    expect(stats(host).slice(1)).toEqual(['Memory', 'Temperature', 'GPU', 'Network', 'Disk'])
    expect(visible(host, 'machine-axis')).toBe(true)
  })

  it('Gauges: rings for what has a ceiling, the temperature against its sensor; rates left out', async () => {
    const { host, inst } = await start({ size: 'L', params: { layout: 'gauges' } })
    const rings = host.findAll({ type: 'Gauge' })
    expect(rings.map((r) => r.props?.label)).toEqual(['CPU', 'Memory', 'Temperature', 'GPU'])
    expect(host.find('machine-gauge-temp').props).toMatchObject({ text: '60 °C' })
    expect(host.prop('machine-gauge-temp', 'value')).toBeCloseTo(60 / 95)
    expect(host.prop('machine-gauge-temp', 'thresholds')).toEqual([80 / 95, 90 / 95])
    expect(host.prop('machine-gauge-cpu', 'thresholds')).toEqual([0.85])
    await host.setWidgetParams(inst, { layout: 'gauges', metrics: ['net', 'disk', 'load'] })
    await host.settle()
    expect(host.findAll({ type: 'Gauge' })).toHaveLength(0)
    expect(host.prop('machine-gauges-none', 'text')).toMatch(/^Rings show what has a ceiling/)
    await host.setWidgetParams(inst, { layout: 'gauges', metrics: EIGHT })
    await host.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    await host.settle()
    expect(host.findAll({ type: 'Gauge' }).map((r) => r.props?.label)).toEqual([
      'CPU',
      'Memory',
      'Temperature',
      'GPU',
      'Space',
    ])
  })

  it('Overlay: up to four percentages in one chart, each its own hue, the current value in the legend', async () => {
    const { host, inst } = await start({
      size: 'L',
      params: { layout: 'overlay', metrics: ['cpu', 'ram', 'swap', 'net', 'gpu', 'vram', 'space'] },
    })
    expect(host.prop('machine-overlay', 'legend')).toEqual(['CPU 55%', 'Memory 50%', 'Swap 0%', 'GPU 14%'])
    expect(host.prop('machine-overlay', 'series')).toHaveLength(4)
    const hues = host.prop('machine-overlay', 'hues') as string[]
    expect(new Set(hues).size).toBe(4)
    expect(visible(host, 'machine-overlay-table')).toBe(false)
    await host.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    await host.settle()
    expect(visible(host, 'machine-overlay-table')).toBe(true)
    expect(host.find('machine-overlay-cpu').props).toMatchObject({ value: '55', detail: 'peak 55%', hue: hues[0] })
    expect(host.prop('machine-overlay', 'axes')).toBe(true)
    await host.setWidgetParams(inst, { layout: 'overlay', metrics: ['net', 'disk'] })
    await host.settle()
    expect(host.prop('machine-overlay-none', 'text')).toMatch(/^The overlay draws percentages/)
  })

  it('List: a row per metric with a sparkline; XL eight rows with average and peak', async () => {
    const { host, inst } = await start({ size: 'L', params: { layout: 'list', metrics: EIGHT } })
    const rows = () =>
      host.findAll({ type: 'Row' }).filter((r) => String(r.props?.testTag ?? '').startsWith('machine-row-'))
    expect(rows()).toHaveLength(6)
    expect(host.prop('machine-value-cpu', 'text')).toBe('55%')
    expect(host.prop('machine-value-net', 'text')).toBe('12 kB/s')
    expect(host.prop('machine-spark-ram', 'series')).toHaveLength(90)
    await host.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    await host.settle()
    expect(rows()).toHaveLength(8)
    expect(host.prop('machine-value-load', 'text')).toBe('1.50')
    await host.setWidgetParams(inst, { layout: 'list', metrics: EIGHT, chart: 'none' })
    await host.settle()
    expect(host.prop('machine-spark-cpu', 'visible')).toBe(false)
  })

  it('a layout kept from L means nothing at S and M', async () => {
    const { host } = await start({ size: 'M', params: { layout: 'gauges' } })
    expect(host.findAll({ type: 'Gauge' })).toHaveLength(0)
    expect(stats(host)).toEqual(['CPU', 'Memory'])
  })
})
