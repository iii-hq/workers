/**
 * GPU, Power, Temperatures, Fans, Battery and SSD health in the test host:
 * their form, what they read, each size, the live values, and a machine
 * that lacks the hardware (an empty state, never a blank cell).
 */
import { describe, expect, it } from 'vitest'
import { resize, sample, snapshot, start } from './fake'

const labels = (host: Awaited<ReturnType<typeof start>>['host']) =>
  host.findAll({ type: 'Stat' }).map((s) => s.props?.label)
/** Enum indexes as the host holds them in List items. */
const BADGE = { default: 0, warn: 2, alert: 3 }
const TONE = { default: 0, muted: 2 }

describe('the GPU widget', () => {
  it('offers its GPU from system::gpus at every size', async () => {
    const { host } = await start('gpu')
    for (const size of ['S', 'M', 'L'] as const) expect(host.widgetForm('gpu', size)).toEqual(['gpu'])
    const decl = (host.ready.widgets as any[]).find((w) => w.id === 'gpu')
    expect(decl.params[0]).toMatchObject({ kind: 'from', fn: 'system::gpus' })
  })

  it('S how busy; M and its memory; L its temperature and power too, each with its history', async () => {
    const s = await start('gpu', { size: 'S' })
    const { host } = s
    expect(host.prop('gpu', 'subtitle')).toBe('AMD Radeon RX 9070')
    expect(labels(host)).toEqual(['Busy'])
    expect(host.find('gpu-busy').props).toMatchObject({ value: '14', unit: '%', chart: 'backdrop' })
    expect(host.prop('gpu-busy', 'series')).toHaveLength(90)
    await resize(s, 'M')
    expect(labels(host)).toEqual(['Busy', 'VRAM'])
    expect(host.find('gpu-vram').props).toMatchObject({ value: '2.4', unit: 'GB of 16 GB' })
    await resize(s, 'L')
    expect(labels(host)).toEqual(['Busy', 'VRAM', 'Temperature', 'Power'])
    expect(host.find('gpu-temp').props).toMatchObject({ value: '52', unit: '°C' })
    expect(host.prop('gpu-temp', 'series')).toHaveLength(90)
    expect(host.find('gpu-power').props).toMatchObject({ value: '149', unit: 'W' })
    // The default GPU follows the unsuffixed series, but not power.gpu, the sum of both GPUs; its sensor is
    // gpu:<id>.
    expect(s.histories.at(-1)?.series).toEqual(['gpu', 'vram', 'power.gpu:card1', 'temp:gpu:card1'])
  })

  it('the only GPU reads power.gpu, the sum that is its own', async () => {
    const one = snapshot({ gpus: [snapshot().gpus[0]] })
    const { histories, host } = await start('gpu', { size: 'L', snapshot: one })
    expect(histories[0].series).toEqual(['gpu', 'vram', 'power.gpu', 'temp:gpu:card1'])
    expect(host.prop('gpu-power', 'value')).toBe('90')
  })

  it('another GPU reads its own series, and its temperature from the snapshot when no sensor is its', async () => {
    const { host, histories } = await start('gpu', { size: 'L', params: { gpu: 'card2' } })
    expect(host.prop('gpu', 'subtitle')).toBe('AMD Radeon 610M')
    expect(histories[0].series).toEqual(['gpu:card2', 'vram:card2', 'power.gpu:card2'])
    expect(host.prop('gpu-busy', 'value')).toBe('1')
    expect(host.find('gpu-vram').props).toMatchObject({ value: '500', unit: 'MB of 2.0 GB' })
    expect(host.find('gpu-temp').props).toMatchObject({ value: '40' })
    expect(host.prop('gpu-temp', 'series') ?? null).toBeNull()
    expect(host.find('gpu-power').props).toMatchObject({ value: '6.0', unit: 'W' })
  })

  it('a sample moves it', async () => {
    const { host } = await start('gpu', { size: 'M' })
    await host.emitObserved('system::on-sample', sample({ gpu: 97, vram: 50 }))
    await host.settle()
    expect(host.prop('gpu-busy', 'value')).toBe('97')
    expect(host.prop('gpu-vram', 'value')).toBe('8.0')
  })

  it('a machine with no GPU, or without the one picked, says so', async () => {
    const none = await start('gpu', { snapshot: snapshot({ gpus: [] }), lacks: ['gpu', 'vram', 'power.gpu'] })
    expect(none.host.prop('gpu-empty-title', 'text')).toBe('No GPU')
    const gone = await start('gpu', { params: { gpu: 'card9' } })
    expect(gone.host.prop('gpu-empty-title', 'text')).toBe('GPU not found')
    expect(gone.host.prop('gpu-empty-text', 'text')).toMatch(/^card9 is not on this machine/)
    // An S cell has two lines for the reason.
    await resize(gone, 'S')
    expect(gone.host.prop('gpu-empty-text', 'text')).toBe('card9 is gone: pick another.')
    await resize(none, 'S')
    expect(none.host.prop('gpu-empty-text', 'text')).toBe('None the worker can read.')
  })

  it('a worker that fails says so, and the first sample draws again', async () => {
    const { host } = await start('gpu', { snapshot: null, failHistory: true })
    expect(host.prop('gpu-error', 'text')).toMatch(/^Couldn't read/)
    await host.emitObserved('system::on-sample', sample({ gpu: 40 }))
    await host.settle()
    expect(host.findAll('gpu-error')).toHaveLength(0)
    expect(host.prop('gpu-busy', 'value')).toBe('40')
  })
})

describe('the Power widget', () => {
  it('S the GPUs with their peak; M and the CPU; L each GPU on its own; history read once', async () => {
    const s = await start('power', { size: 'S' })
    const { host } = s
    expect(labels(host)).toEqual(['GPUs'])
    expect(host.find('power-gpu').props).toMatchObject({
      value: '90',
      unit: 'W',
      detail: 'peak 90 W',
      chart: 'backdrop',
    })
    await resize(s, 'M')
    expect(labels(host)).toEqual(['GPUs', 'CPU'])
    expect(host.prop('power', 'badge')).toBe('155 W')
    await resize(s, 'L')
    expect(labels(host)).toEqual(['AMD Radeon RX 9070', 'AMD Radeon 610M', 'CPU'])
    expect(host.prop('power-gpu:card1', 'detail')).toBe('peak 149 W')
    expect(s.histories).toHaveLength(1)
    expect(s.histories[0].series).toEqual(['power.gpu', 'power.cpu', 'power.gpu:card1', 'power.gpu:card2'])
  })

  it('one source fills the cell with its average and the time of its peak', async () => {
    const { host } = await start('power', {
      size: 'M',
      snapshot: snapshot({ power: [{ id: 'gpu:card1', label: 'GPU', w: 80 }] }),
      lacks: ['power.cpu', 'power.gpu:card2'],
    })
    expect(labels(host)).toEqual(['GPU'])
    expect(host.prop('power-gpu', 'detail')).toMatch(/^avg 90 W · peak 90 W at \d\d:\d\d$/)
  })

  it('a machine with no power readings says why', async () => {
    const { host } = await start('power', { snapshot: snapshot({ power: [] }), lacks: ['power'] })
    expect(host.prop('power-empty-title', 'text')).toBe('No power readings')
  })
})

describe('the Temperatures widget', () => {
  it('M: every sensor with a bar against its own limit, the ones near it first', async () => {
    const { host, histories } = await start('temps', { size: 'M' })
    expect(host.prop('temps', 'subtitle')).toBe('5 sensors')
    expect(histories).toHaveLength(0)
    const items = host.items('temps-list') as any[]
    expect(items.map((i) => i.key)).toEqual(['cpu', 'nvme0', 'gpu:card1', 'mem0', 'board'])
    expect(items[0]).toMatchObject({ kind: 0, label: 'CPU (Tctl)', value: '62 °C', values: [61.5], max: 95 })
    // No limit of its own: against 100 °C.
    expect(items[3]).toMatchObject({ max: 100, limit: '' })
    await host.emitObserved('system::on-sample', sample({ 'temp:cpu': 91, 'temp:board': 83 }))
    await host.settle()
    const hot = host.items('temps-list') as any[]
    expect(hot.map((i) => i.key)).toEqual(['cpu', 'board', 'nvme0', 'gpu:card1', 'mem0'])
    expect(hot[0]).toMatchObject({ value: '91 °C', hues: ['rose'], variant: BADGE.alert })
    expect(hot[1]).toMatchObject({ value: '83 °C', hues: ['amber'], variant: BADGE.warn })
    expect(host.prop('temps', 'tone')).toBe('danger')
  })

  it('L and XL: each sensor with its history and a tinted value; XL with its limit', async () => {
    const s = await start('temps', { size: 'L' })
    expect(s.histories[0].series).toEqual(['temp:cpu', 'temp:nvme0', 'temp:gpu:card1', 'temp:mem0', 'temp:board'])
    const items = s.host.items('temps-list') as any[]
    expect(items[0]).toMatchObject({ kind: 1, wide: false, variant: BADGE.default })
    expect(items[0].points).toHaveLength(90)
    await resize(s, 'XL')
    expect((s.host.items('temps-list') as any[])[0]).toMatchObject({ wide: true, limit: 'max 95 °C' })
  })

  it('a machine with no sensor says so', async () => {
    const { host } = await start('temps', { snapshot: snapshot({ temps: [] }) })
    expect(host.prop('temps-empty-title', 'text')).toBe('No temperature sensors')
  })
})

describe('the Fans widget', () => {
  it('each fan live; a stopped fan reads stopped', async () => {
    const { host } = await start('fans', { size: 'M' })
    expect(host.prop('fans', 'subtitle')).toBe('1 of 2 spinning')
    expect(host.items('fans-list')).toMatchObject([
      { key: 'cpu_fan', label: 'CPU fan', value: '1240 RPM', tone: TONE.default },
      { key: 'gpu1', label: 'GPU fan', value: 'stopped', tone: TONE.muted },
    ])
    await host.emitObserved('system::on-sample', sample({ 'fan:gpu1': 812.4 }))
    await host.settle()
    expect((host.items('fans-list') as any[])[1]).toMatchObject({ value: '812 RPM', tone: TONE.default })
    expect(host.prop('fans', 'subtitle')).toBe('2 of 2 spinning')
  })

  it('L adds each fan history', async () => {
    const { host, histories } = await start('fans', { size: 'L' })
    expect(histories[0].series).toEqual(['fan:cpu_fan', 'fan:gpu1'])
    expect((host.items('fans-list') as any[])[0]).toMatchObject({ kind: 1 })
    expect((host.items('fans-list') as any[])[0].points).toHaveLength(90)
  })

  it('a machine with no fan sensor says so', async () => {
    const { host } = await start('fans', { snapshot: snapshot({ fans: [] }), lacks: ['fan'] })
    expect(host.prop('fans-empty-title', 'text')).toBe('No fans')
  })
})

describe('the Battery widget', () => {
  it('S the charge and when it is full, over the last hour; M its health and cycles', async () => {
    const s = await start('battery', { size: 'S' })
    expect(s.histories[0]).toEqual({ series: ['battery'], window: '1h' })
    expect(s.host.find('battery-charge').props).toMatchObject({
      value: '72',
      unit: '%',
      detail: 'full in 52 min',
      chart: 'backdrop',
    })
    expect(s.host.prop('battery-health', 'visible')).toBe(false)
    await resize(s, 'M')
    expect(s.host.prop('battery-charge', 'detail')).toBe('charging · full in 52 min')
    expect(s.host.prop('battery-health', 'visible')).not.toBe(false)
    expect(s.host.prop('battery-health-pct', 'text')).toBe('91%')
    expect(s.host.prop('battery-cycles', 'text')).toBe('412')
  })

  it('a battery running low tints the frame and says how long it lasts', async () => {
    const low = snapshot({ battery: { pct: 9, state: 'discharging', time_s: 1500, health_pct: null, cycles: null } })
    const { host } = await start('battery', { size: 'M', snapshot: low })
    await host.emitObserved('system::on-sample', sample({ battery: 9 }))
    await host.settle()
    expect(host.prop('battery', 'tone')).toBe('danger')
    expect(host.find('battery-charge').props).toMatchObject({ value: '9', detail: '25 min left', hue: 'rose' })
    expect(host.prop('battery-health-pct', 'text')).toBe('–')
  })

  it('a machine on mains power says so', async () => {
    const { host } = await start('battery', { snapshot: snapshot({ battery: null }), lacks: ['battery'] })
    expect(host.prop('battery-empty-title', 'text')).toBe('No battery')
  })
})

describe('the SSD health widget', () => {
  it('each drive: its wear, writes, errors, hours and temperature, read without following samples', async () => {
    const { host } = await start('ssd', { size: 'M' })
    expect(host.subscriptions.size).toBe(0)
    expect(host.items('ssd-list')).toMatchObject([
      {
        key: 'nvme0',
        model: 'Samsung 990 PRO 2TB',
        temp: '44 °C',
        values: [3],
        line: '3% worn · 41 TB written · no errors · 8213 h on',
      },
    ])
    expect(host.prop('ssd-others', 'visible')).toBe(false)
  })

  it('a drive the worker may not read says what it needs; one that does not report says so', async () => {
    const denied = await start('ssd', {
      snapshot: snapshot({ ssd: [{ id: 'nvme0', model: 'Samsung 990 PRO 2TB', error: 'permission' }] }),
    })
    expect(denied.host.prop('ssd-empty-title', 'text')).toBe('Drive health needs permission')
    expect(denied.host.prop('ssd-empty-text', 'text')).toMatch(/root or give it CAP_SYS_ADMIN/)
    const unsupported = await start('ssd', {
      snapshot: snapshot({ ssd: [{ id: 'sda', model: 'USB stick', error: 'unsupported' }] }),
    })
    expect(unsupported.host.prop('ssd-empty-title', 'text')).toBe('No drive health here')
    const none = await start('ssd', { snapshot: snapshot({ ssd: [] }) })
    expect(none.host.prop('ssd-empty-title', 'text')).toBe('No NVMe drives')
  })

  it('the drives it reads, and a line for the ones it may not', async () => {
    const both = snapshot({
      ssd: [
        {
          id: 'nvme0',
          model: 'Samsung 990 PRO 2TB',
          wear_pct: 92,
          written_bytes: 1.2e15,
          errors: 2,
          power_on_h: 30_000,
          c: 50,
        },
        { id: 'nvme1', model: 'WD SN850X', error: 'permission' },
      ],
    })
    const { host } = await start('ssd', { size: 'L', snapshot: both })
    expect(host.items('ssd-list')).toHaveLength(1)
    expect((host.items('ssd-list') as any[])[0]).toMatchObject({
      hues: ['amber'],
      line: '92% worn · 1.2 PB written · 2 errors · 30000 h on',
    })
    expect(host.prop('ssd-others', 'text')).toBe('WD SN850X: needs root or CAP_SYS_ADMIN')
    expect(host.prop('ssd', 'tone')).toBe('attention')
  })

  it('reads again every five minutes while visible', async () => {
    const s = await start('ssd')
    expect(s.snapshots).toBe(1)
    await s.host.tick(300_000)
    await s.host.settle()
    expect(s.snapshots).toBe(2)
  })
})
