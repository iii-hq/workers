/**
 * Load, Cores and Pressure in the test host: what they read, each size,
 * the live values, the heat map at a large core count, and a machine
 * without per-CPU or PSI figures.
 */
import { describe, expect, it } from 'vitest'
import { resize, sample, snapshot, start, statsPerRow } from './fake'

describe('the Load widget', () => {
  it('S the minute load against the threads, with its history; M the three and what they mean', async () => {
    const s = await start('load', { size: 'S' })
    expect(s.histories[0]).toEqual({ series: ['load'], window: '15m' })
    expect(s.host.find('load-1').props).toMatchObject({ value: '1.50', detail: 'of 16 threads', chart: 'backdrop' })
    expect(s.host.prop('load-1', 'series')).toHaveLength(90)
    await resize(s, 'M')
    expect(s.host.findAll({ type: 'Stat' }).map((x) => x.props?.label)).toEqual(['1 min', '5 min', '15 min'])
    expect(s.host.prop('load-5', 'value')).toBe('1.40')
    expect(s.host.prop('load-15', 'value')).toBe('2.54')
    expect(s.host.prop('load-sentence', 'text')).toBe('1.50 of 16 threads busy over the last minute')
    await s.host.emitObserved('system::on-sample', sample({ load: 17.25 }))
    await s.host.settle()
    expect(s.host.prop('load-sentence', 'text')).toBe('17.25 of 16 threads busy over the last minute')
    expect(s.host.prop('load', 'tone')).toBe('attention')
    expect(s.host.prop('load-1', 'hue')).toBe('rose')
  })

  it('has no parameters', async () => {
    const { host } = await start('load')
    expect(host.widgetForm('load', 'S')).toEqual([])
    expect(host.widgetForm('load', 'M')).toEqual([])
  })
})

describe('the Cores widget', () => {
  it('a cell per logical CPU, its length and colour the load, and what stands out', async () => {
    const s = await start('cores', { size: 'M' })
    const { host } = s
    expect(s.histories).toHaveLength(0)
    const cells = host.findAll({ type: 'Meter' })
    expect(cells).toHaveLength(16)
    expect(host.find('cores-0').props).toMatchObject({ values: [100], hues: ['rose'], max: 100 })
    expect(host.find('cores-5').props).toMatchObject({ values: [64], hues: ['amber'] })
    expect(host.find('cores-1').props).toMatchObject({ values: [12], hues: ['blue'] })
    expect(host.prop('cores-detail', 'text')).toBe('16 threads · one pinned at 100%')
    await host.emitObserved('system::on-sample', sample({ 'cpu:0': 40, 'cpu:5': 20, 'cpu:3': 88 }))
    await host.settle()
    expect(host.find('cores-3').props).toMatchObject({ values: [88], hues: ['rose'] })
    expect(host.prop('cores-detail', 'text')).toBe('16 threads · 1 above 85%')
    // The cells stay: a sample changes their props.
    expect(host.findAll({ type: 'Meter' }).map((m) => m.id)).toEqual(cells.map((m) => m.id))
    // M bars alone; L and XL four by four, each cell with its CPU's number and load above the bar.
    expect(host.prop('cores-0', 'thickness')).toBeLessThanOrEqual(10)
    const labelRow = () =>
      host
        .findAll({ type: 'Row' })
        .find((r) => (r.slots?.children ?? []).some((c) => c.props?.testTag === 'cores-0-load'))
    expect(labelRow()?.props?.visible).toBe(false)
    for (const size of ['L', 'XL'] as const) {
      await resize(s, size)
      expect(host.findAll({ type: 'Meter' })).toHaveLength(16)
      expect(host.find('cores-grid').slots?.children).toHaveLength(4)
      expect(host.prop('cores-3', 'thickness')).toBeLessThanOrEqual(10)
      expect(host.prop('cores-3-load', 'text')).toBe('88%')
      expect(labelRow()?.props?.visible).not.toBe(false)
    }
  })

  it('many CPUs: smaller cells while they fit, then one bar per CPU', async () => {
    const many = (n: number) =>
      snapshot({ cpu: { ...snapshot().cpu, threads: n, cores: Array.from({ length: n }, (_, i) => i % 100) } })
    const s = await start('cores', { size: 'XL', snapshot: many(128) })
    expect(s.host.findAll({ type: 'Meter' })).toHaveLength(128)
    const rows = s.host.find('cores-grid').slots?.children ?? []
    expect(rows.length).toBeGreaterThan(1)
    expect(s.host.prop('cores-detail', 'text')).toBe('128 threads · one pinned at 100%')
    const m = await start('cores', { size: 'M', snapshot: many(192) })
    expect(m.host.findAll({ type: 'Meter' })).toHaveLength(0)
    expect(m.host.prop('cores-chart', 'series')).toHaveLength(192)
    expect(m.host.prop('cores-chart', 'kind')).toBe('bar')
  })

  it('without the per-CPU figures it says so', async () => {
    const bare = snapshot({ cpu: { model: 'x', threads: 0, usage: null, mhz: null, load: [] } })
    const { host } = await start('cores', { snapshot: bare, lacks: ['cpu:'] })
    expect(host.prop('cores-empty-title', 'text')).toBe('No per-CPU figures')
  })
})

describe('the Pressure widget', () => {
  it('S the resource tasks wait on most; M the three; L each with its peak', async () => {
    const s = await start('pressure', { size: 'S' })
    expect(s.histories[0]).toEqual({ series: ['psi.cpu', 'psi.mem', 'psi.io'], window: '15m' })
    expect(s.host.findAll({ type: 'Stat' }).map((x) => x.props?.label)).toEqual(['I/O'])
    expect(s.host.find('pressure-io').props).toMatchObject({ value: '12', unit: '%', hue: 'amber', chart: 'backdrop' })
    await resize(s, 'M')
    expect(s.host.findAll({ type: 'Stat' }).map((x) => x.props?.label)).toEqual(['CPU', 'Memory', 'I/O'])
    expect(s.host.prop('pressure-mem', 'value')).toBe('0.5')
    expect(s.host.prop('pressure', 'subtitle')).toBe('Time some task waited, last minute')
    await resize(s, 'L')
    expect(s.host.prop('pressure-io', 'detail')).toBe('peak 12%')
    expect(s.host.prop('pressure-io', 'series')).toHaveLength(90)
    expect(statsPerRow(s.host)).toBe(3)
    await s.host.emitObserved('system::on-sample', sample({ 'psi.mem': 31 }))
    await s.host.settle()
    expect(s.host.prop('pressure', 'tone')).toBe('attention')
    await resize(s, 'S')
    expect(s.host.findAll({ type: 'Stat' }).map((x) => x.props?.label)).toEqual(['Memory'])
  })

  it('a machine without PSI says so', async () => {
    const { host } = await start('pressure', { snapshot: snapshot({ pressure: null }), lacks: ['psi'] })
    expect(host.prop('pressure-empty-title', 'text')).toBe('No pressure figures')
  })
})
