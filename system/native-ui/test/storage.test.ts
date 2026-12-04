/**
 * Volumes and Traffic in the test host: their form, what they read, each
 * size, the live values, and a machine without the volume or the device.
 */
import { describe, expect, it } from 'vitest'
import { niceCeil } from '../src/data'
import { resize, sample, snapshot, start } from './fake'

describe('the Volumes widget', () => {
  it('every volume with a bar, the fullest first, live', async () => {
    const { host, histories } = await start('volumes', { size: 'M' })
    expect(histories).toHaveLength(0)
    expect(host.items('volumes-list')).toEqual([
      { key: '/data', mount: '/data', text: '95% · 950 GB of 1.0 TB', values: [95], hues: ['rose'] },
      { key: '/', mount: '/', text: '50% · 1.0 TB of 2.0 TB', values: [50], hues: ['blue'] },
    ])
    expect(host.prop('volumes', 'subtitle')).toBe('2 volumes')
    expect(host.prop('volumes', 'badge')).toBe('1 full')
    expect(host.prop('volumes', 'tone')).toBe('attention')
    await host.emitObserved('system::on-sample', sample({ 'space:/data': 60, 'space:/': 80 }))
    await host.settle()
    expect(host.items('volumes-list')).toMatchObject([
      { key: '/', text: '80% · 1.6 TB of 2.0 TB', hues: ['amber'] },
      { key: '/data', text: '60% · 600 GB of 1.0 TB', hues: ['blue'] },
    ])
    expect(host.prop('volumes', 'tone') ?? 'default').toBe('default')
  })

  it('a machine with no volume says so', async () => {
    const { host } = await start('volumes', { snapshot: snapshot({ volumes: [] }) })
    expect(host.prop('volumes-empty-title', 'text')).toBe('No volumes')
  })
})

describe('the Traffic widget', () => {
  it('offers the interface for the network and the disk for the disk', async () => {
    const { host } = await start('traffic')
    expect(host.widgetForm('traffic', 'M')).toEqual(['source', 'interface'])
    expect(host.widgetForm('traffic', 'XL', { source: 'disk' })).toEqual(['source', 'disk'])
    const decl = (host.ready.widgets as any[]).find((w) => w.id === 'traffic')
    expect(decl.params.map((p: any) => p.fn ?? null)).toEqual([null, 'system::interfaces', 'system::disks'])
  })

  it('M: in above the line and out below, on one scale, with the rates now in the legend', async () => {
    const s = await start('traffic', { size: 'M' })
    const { host } = s
    expect(s.histories[0]).toEqual({ series: ['net.rx', 'net.tx'], window: '15m' })
    expect(host.prop('traffic', 'subtitle')).toBe('All interfaces')
    const series = host.prop('traffic-chart', 'series') as number[][]
    expect(series[0][0]).toBe(10)
    expect(series[1][0]).toBe(-2)
    expect(host.find('traffic-chart').props).toMatchObject({
      kind: 'area',
      min: -2,
      max: 10,
      unit: 'kB/s',
      legend: ['↓ in 10 kB/s', '↑ out 2.0 kB/s'],
      thresholds: [{ value: 0 }],
    })
    expect(host.prop('traffic-detail', 'visible')).toBe(false)
    await host.emitObserved('system::on-sample', sample({ 'net.rx': 1_260_000, 'net.tx': 3_100 }))
    await host.settle()
    expect(host.prop('traffic-chart', 'unit')).toBe('MB/s')
    // Each side as tall as it needs, on the one scale: a quiet upload keeps a thin band under the line.
    expect([host.prop('traffic-chart', 'min'), host.prop('traffic-chart', 'max')]).toEqual([-0.2, 1.5])
    expect(host.prop('traffic-chart', 'legend')).toEqual(['↓ in 1.3 MB/s', '↑ out 3.1 kB/s'])
  })

  it('L adds the peaks and what went through; XL the axes and the two sides as numbers', async () => {
    const s = await start('traffic', { size: 'L' })
    const { host } = s
    expect(host.prop('traffic-detail', 'visible')).not.toBe(false)
    const lines = (host.find('traffic-detail').slots?.children ?? []).map((t) => t.props?.text)
    expect(lines[0]).toMatch(/^Peak ↓ 10 kB\/s at \d\d:\d\d · ↑ 2\.0 kB\/s at \d\d:\d\d$/)
    expect(lines[1]).toBe('9.0 MB in · 1.8 MB out over 15 min')
    await resize(s, 'XL')
    expect(host.prop('traffic-chart', 'axes')).toBe(true)
    expect(host.find('traffic-in').props).toMatchObject({ label: '↓ In', value: '10', unit: 'kB/s' })
    expect(host.prop('traffic-out', 'detail')).toMatch(/^peak 2\.0 kB\/s at \d\d:\d\d$/)
    expect(host.prop('traffic-total', 'text')).toBe('9.0 MB in · 1.8 MB out over 15 min')
  })

  it('a disk or an interface of its own reads its series', async () => {
    const s = await start('traffic', { size: 'L', params: { source: 'disk', disk: 'nvme0n1' } })
    expect(s.histories[0].series).toEqual(['disk.read:nvme0n1', 'disk.write:nvme0n1'])
    expect(s.host.prop('traffic', 'subtitle')).toBe('nvme0n1')
    expect(s.host.prop('traffic-chart', 'legend')).toEqual(['↓ read 8.9 kB/s', '↑ write 1.0 kB/s'])
    await s.host.setWidgetParams(s.inst, { source: 'network', interface: 'enp8s0' })
    await s.host.settle()
    expect(s.histories.at(-1)?.series).toEqual(['net.rx:enp8s0', 'net.tx:enp8s0'])
  })

  it('its scale ends on a round number', () => {
    expect([390.66, 10, 1.26, 0.07, 7.2, 0].map(niceCeil)).toEqual([400, 10, 1.5, 0.08, 8, 1])
  })

  it('a device the machine does not report says so', async () => {
    const { host } = await start('traffic', { params: { interface: 'wlan9' } })
    expect(host.prop('traffic-empty-title', 'text')).toBe('Nothing to show')
    expect(host.prop('traffic-empty-text', 'text')).toBe('This machine reports no traffic for wlan9.')
  })
})
