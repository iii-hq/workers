/**
 * The Machine widget in the test host: its declaration in ready, what it
 * reads and observes, each size, a sample moving it, the parameters
 * changing in place, a machine without a GPU, the app going to the
 * background, and a worker that fails.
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
    ...(gpu ? { gpu: ramp(5, 0.1), vram: flat(12) } : {}),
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
  options: { size?: Size; params?: Json; gpu?: boolean; failHistory?: boolean; failFollow?: boolean } = {},
): Promise<Started> {
  const histories: Json[] = []
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'system',
    catalog: 4,
    calls: {
      'system::history': (payload) => {
        const { series, window } = payload as { series: string[]; window: string }
        histories.push(payload as Json)
        if (options.failHistory) throw new Error('the worker is away')
        const [step, points] = ({ '1m': [1, 60], '15m': [10, 90], '1h': [60, 60], '24h': [900, 96] } as const)[
          window as '15m'
        ] ?? [10, 90]
        const have = all(points, options.gpu ?? true)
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

describe('the Machine widget', () => {
  it('is declared in ready at catalogue 4, its volumes from system::volumes, while the page stays at 3', async () => {
    const { host } = await start()
    expect(host.ready.catalog).toBe(3)
    const widgets = (host.ready as unknown as { widgets: Json[] }).widgets
    expect(widgets.map((w) => w.id)).toEqual(['machine'])
    expect(widgets[0]).toMatchObject({ title: 'Machine', icon: 'cpu', sizes: ['S', 'M', 'L', 'XL'], catalog: 4 })
    const params = widgets[0].params as Json[]
    expect(params.map((p) => p.key)).toEqual(['metrics', 'window', 'volume'])
    expect(params[0]).toMatchObject({
      kind: 'many',
      default: ['cpu', 'ram', 'temp', 'gpu', 'net', 'disk'],
      max: { S: 1, M: 2, L: 4, XL: 6 },
    })
    expect(params[2]).toMatchObject({ kind: 'from', fn: 'system::volumes', when: { metrics: 'space' } })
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

  it('M: two numbers with no sparkline, no subtitle, and a tap opens the System page', async () => {
    const { host } = await start()
    expect(host.prop('machine', 'open')).toBe('root')
    expect(host.prop('machine', 'tone') ?? 'default').toBe('default')
    expect(host.prop('machine', 'subtitle')).toBeUndefined()
    expect(stats(host)).toEqual(['CPU', 'Memory'])
    expect(host.find('machine-cpu').props).toMatchObject({ value: '55', unit: '%', icon: 'cpu', hue: 'blue' })
    expect(host.prop('machine-cpu', 'series') ?? null).toBeNull()
  })

  it('S shows one; L four with sparklines; XL a chart and six, in place', async () => {
    const { host, inst, histories } = await start({ size: 'S' })
    expect(stats(host)).toEqual(['CPU'])
    await host.resizeWidget(inst, { size: 'L', ...BOX.L })
    await host.settle()
    expect(stats(host)).toEqual(['CPU', 'Memory', 'Temperature', 'GPU'])
    expect(host.prop('machine', 'subtitle')).toBe('Last 15 min')
    expect(host.prop('machine-ram', 'series')).toHaveLength(90)
    await host.resizeWidget(inst, { size: 'XL', ...BOX.XL })
    await host.settle()
    expect(stats(host)).toEqual(['CPU', 'Memory', 'Temperature', 'GPU', 'Network', 'Disk'])
    expect(host.find('machine-net').props).toMatchObject({ value: '12', unit: 'kB/s' })
    expect(host.find('machine-disk').props).toMatchObject({ value: '9.9', unit: 'kB/s' })
    expect(host.prop('machine-cpu', 'series') ?? null).toBeNull()
    expect(host.prop('machine-chart', 'legend')).toEqual(['CPU', 'GPU'])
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
    expect(stats(host)).toEqual(['CPU', 'Memory', 'Temperature', 'Network', 'Disk'])
    expect(host.prop('machine-chart', 'legend')).toEqual(['CPU'])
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
