/**
 * The System page in the test host: what it reads and observes, the chart
 * and the tiles it draws from them, a sample moving them forward, the
 * window picker, the page going off screen, a worker that fails, and an
 * app too old for catalogue 3.
 */
import { createTestHost, type Env, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, inject, it } from 'vitest'

type Json = Record<string, any>

const GB = 1_000_000_000
const STEP = 10_000
const END = Math.floor(Date.now() / STEP) * STEP

function snapshot(overrides: Json = {}): Json {
  return {
    at: END,
    host: {
      name: 'workstation',
      os: 'Ubuntu 26.04.1 LTS',
      kernel: '7.0.0-43-generic',
      arch: 'x86_64',
      uptime_s: 3 * 86_400 + 4 * 3_600,
    },
    cpu: { model: 'AMD Ryzen 7 9800X3D', threads: 16, usage: 21, mhz: 5224, load: [1.1, 1.4, 2.54] },
    memory: { total: 96 * GB, used: 48 * GB, available: 48 * GB, swap_total: 8 * GB, swap_used: 0 },
    temps: [{ id: 'cpu', label: 'CPU (Tctl)', c: 69.1 }],
    gpus: [
      {
        id: 'card1',
        name: 'AMD Radeon RX 9070',
        busy: 23,
        vram_used: 2 * GB,
        vram_total: 16 * GB,
        c: 37,
      },
    ],
    disks: [{ id: 'nvme0n1', read_bps: 0, write_bps: 81_920, busy: 0.4 }],
    volumes: [
      { mount: '/', fs: 'ext4', total: 4000 * GB, used: 1900 * GB, available: 1840 * GB },
      { mount: '/data', fs: 'xfs', total: 1000 * GB, used: 950 * GB, available: 50 * GB },
    ],
    net: [{ id: 'enp8s0', rx_bps: 12_400, tx_bps: 3_100 }],
    net_virtual: ['docker0', 'lo'],
    ...overrides,
  }
}

/** A 15-minute history: 90 points, the last one `end_at`. */
function history(window = '15m', step_s = 10, points = 90): Json {
  const ramp = (from: number, by: number) => Array.from({ length: points }, (_, i) => from + i * by)
  return {
    window,
    step_s,
    end_at: END,
    series: {
      cpu: ramp(10, 0.5),
      gpu: ramp(5, 0.1),
      ram: Array.from({ length: points }, () => 50),
      temp: Array.from({ length: points }, (_, i) => (i < 3 ? null : 60)),
      'disk.read': ramp(0, 100),
      'disk.write': ramp(1_000, 0),
      'net.rx': ramp(10_000, 0),
      'net.tx': ramp(2_000, 0),
    },
  }
}

interface Started {
  host: TestHost
  histories: Json[]
}

async function start(options: { snapshot?: Json; env?: Partial<Env>; failHistory?: boolean } = {}): Promise<Started> {
  const histories: Json[] = []
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'system',
    catalog: 3,
    env: options.env,
    calls: {
      'system::snapshot': () => options.snapshot ?? snapshot(),
      'system::history': (payload) => {
        histories.push(payload as Json)
        if (options.failHistory) throw new Error('the worker is away')
        const window = (payload as Json).window as string
        const steps: Record<string, [number, number]> = {
          '1m': [1, 60],
          '15m': [10, 90],
          '1h': [60, 60],
          '24h': [900, 96],
        }
        const [step, points] = steps[window] ?? [10, 90]
        return history(window, step, points)
      },
    },
  })
  await host.mount('root')
  await host.settle()
  return { host, histories }
}

const series = (host: TestHost, tag: string) => host.prop(tag, 'series') as any

describe('the System page', () => {
  it('declares catalogue 3 and one page, and stays small', async () => {
    expect(inject('bundleBytes')).toBeLessThan(128 * 1024)
    const { host } = await start()
    expect(host.failed).toBeNull()
    expect(host.ready.catalog).toBe(3)
    expect(host.ready.pages).toEqual([{ name: 'root', modal: false, fullScreen: false }])
  })

  it('observes system::on-sample, then reads the machine and 15 minutes of history', async () => {
    const { host, histories } = await start()
    const subs = [...host.subscriptions.values()]
    expect(subs.map((s) => s.fn)).toEqual(['system::on-sample'])
    expect(histories).toEqual([
      { series: ['cpu', 'gpu', 'ram', 'temp', 'disk.read', 'disk.write', 'net.rx', 'net.tx'], window: '15m' },
    ])
    expect(host.prop('host', 'visible')).not.toBe(false)
    expect(host.find('uptime').props?.text).toBe('Up 3 d 4 h · AMD Ryzen 7 9800X3D · 16 threads')
    expect(host.find('load').props?.text).toBe('Load 1.10 · 1.40 · 2.54')
    expect(host.prop('window', 'selected')).toBe(1)
  })

  it('draws the CPU and the GPU on one chart with the 85 % line', async () => {
    const { host } = await start()
    const s = series(host, 'cpu-chart')
    expect(s).toHaveLength(2)
    expect(s[0]).toHaveLength(90)
    expect(s[0][0]).toBe(10)
    expect(s[1][89]).toBeCloseTo(13.9)
    expect(host.prop('cpu-chart', 'legend')).toEqual(['CPU', 'GPU'])
    expect(host.prop('cpu-chart', 'thresholds')).toEqual([{ value: 85, tone: 'warning', label: '85%' }])
    expect(host.prop('cpu-chart', 'max')).toBe(100)
    const labels = host.prop('cpu-chart', 'labels') as string[]
    expect(labels).toHaveLength(90)
    expect(labels[89]).toMatch(/^\d\d:\d\d:\d\d$/)
  })

  it('a machine without a GPU draws the CPU alone and no GPU tile', async () => {
    const { host } = await start({ snapshot: snapshot({ gpus: [] }) })
    const s = series(host, 'cpu-chart')
    expect(s).toHaveLength(90)
    expect(host.prop('cpu-chart', 'legend')).toEqual(['CPU'])
    expect(host.findAll('stat-gpu')).toHaveLength(0)
  })

  it('tiles memory, temperature, GPU, disk and network with sparklines', async () => {
    const { host } = await start()
    expect(host.find('stat-memory').props).toMatchObject({
      label: 'Memory',
      value: '50',
      unit: '%',
      icon: 'layers',
      hue: 'purple',
      detail: '48 GB of 96 GB',
    })
    expect(host.find('stat-temp').props).toMatchObject({ value: '60', unit: '°C', detail: 'CPU (Tctl)' })
    expect((host.prop('stat-temp', 'series') as unknown[]).slice(0, 4)).toEqual([null, null, null, 60])
    expect(host.find('stat-gpu').props).toMatchObject({ value: '14', detail: 'AMD Radeon RX 9070' })
    // Disk: read + write; 8.9 kB/s read and 1 kB/s written at the end.
    expect(host.find('stat-disk').props).toMatchObject({ value: '9.9', unit: 'kB/s' })
    expect(host.find('stat-net').props).toMatchObject({
      value: '12',
      unit: 'kB/s',
      detail: 'In 10 kB/s · out 2.0 kB/s',
    })
  })

  it('a sample moves the tiles and the newest point forward', async () => {
    const { host } = await start()
    const n = await host.emitObserved('system::on-sample', {
      at: END + 2_000,
      values: {
        cpu: 40,
        gpu: 70,
        ram: 62.5,
        temp: 71.2,
        vram: 13,
        'disk.read': 0,
        'disk.write': 0,
        'net.rx': 0,
        'net.tx': 0,
      },
    })
    expect(n).toBe(1)
    await host.settle()
    expect(host.prop('stat-memory', 'value')).toBe('63')
    expect(host.prop('stat-temp', 'value')).toBe('71')
    expect(host.prop('stat-gpu', 'detail')).toBe('VRAM 13 % · AMD Radeon RX 9070')
    // Same 10 s slot: the newest point is the mean of what it holds.
    const s = series(host, 'cpu-chart')
    expect(s[0]).toHaveLength(90)
    expect(s[0][89]).toBeCloseTo((54.5 + 40) / 2)

    // The next slot: one point appended, the oldest dropped.
    await host.emitObserved('system::on-sample', { at: END + STEP + 500, values: { cpu: 20 } })
    await host.settle()
    const next = series(host, 'cpu-chart')
    expect(next[0]).toHaveLength(90)
    expect(next[0][89]).toBe(20)
    expect(next[0][0]).toBe(10.5)
    // A series the sample did not carry gets a gap.
    expect(next[1][89]).toBeNull()
  })

  it('the window picker reads that window’s history', async () => {
    const { host, histories } = await start()
    await host.select('window', 2)
    await host.settle()
    expect(histories.at(-1)).toMatchObject({ window: '1h' })
    expect(series(host, 'cpu-chart')[0]).toHaveLength(60)
    const labels = host.prop('cpu-chart', 'labels') as string[]
    expect(labels[59]).toMatch(/^\d\d:\d\d$/)
    await host.select('window', 3)
    await host.settle()
    expect(histories.at(-1)).toMatchObject({ window: '24h' })
    expect(series(host, 'cpu-chart')[0]).toHaveLength(96)
  })

  it('shows each volume with a meter that turns amber, then rose, as it fills', async () => {
    const { host } = await start()
    expect(host.prop('meter-/', 'values')).toEqual([(1900 / 3740) * 100])
    expect(host.prop('meter-/', 'hues')).toEqual(['blue'])
    expect(host.prop('meter-/data', 'hues')).toEqual(['rose'])
    await host.emitObserved('system::on-sample', { at: END + 1_000, values: { 'space:/': 80 } })
    await host.settle()
    expect(host.prop('meter-/', 'values')).toEqual([80])
    expect(host.prop('meter-/', 'hues')).toEqual(['amber'])
  })

  it('stops observing off screen and starts again when back', async () => {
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

  it('a wide window puts the five tiles on one row', async () => {
    const tileRows = (host: TestHost) =>
      host
        .findAll({ type: 'Row' })
        .filter((r) => Object.values(r.slots ?? {}).some((list) => list.some((c) => c.type === 'Stat')))
    expect(tileRows((await start({ env: { windowClass: 'wide' } })).host)).toHaveLength(1)
    expect(tileRows((await start()).host)).toHaveLength(3)
  })

  it('a worker that fails says so and offers to read again', async () => {
    const { host, histories } = await start({ failHistory: true })
    expect(host.failed).toBeNull()
    expect(host.prop('error', 'text')).toMatch(/^Couldn't read the history: /)
    expect(host.prop('retry', 'visible')).not.toBe(false)
    await host.press('retry')
    await host.settle()
    expect(histories).toHaveLength(2)
  })

  it('malformed samples change nothing', async () => {
    const { host } = await start()
    const before = series(host, 'cpu-chart')
    for (const bad of [null, 7, 'x', { at: 'soon', values: {} }, { at: END + 1, values: null }]) {
      await host.emitObserved('system::on-sample', bad as any)
    }
    await host.settle()
    expect(host.failed).toBeNull()
    expect(series(host, 'cpu-chart')).toEqual(before)
  })
})

it('an iii app that speaks only catalogue 2 does not run it', async () => {
  await expect(createTestHost({ bundle: inject('bundle'), ns: 'system', catalog: 2 })).rejects.toThrow(/catalog 3/)
})
