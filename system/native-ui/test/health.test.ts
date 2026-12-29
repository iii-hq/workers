/**
 * The Health widget: its rules, as plain functions (src/rules.ts), and the
 * widget in the test host: calm while all is well, a warning when
 * something stays past its limit, danger when it is critical.
 */
import { describe, expect, it } from 'vitest'
import { checkHealth, type HealthInput, headline } from '../src/rules'
import { GB, resize, sample, snapshot, start } from './fake'

const N = 90
/** `n` points of `v` at the end of 90, the rest at `rest`. */
const tail = (n: number, v: number, rest = 20) => Array.from({ length: N }, (_, i) => (i >= N - n ? v : rest))

function input(over: Partial<HealthInput> = {}): HealthInput {
  return {
    mac: false,
    step_s: 10,
    series: { cpu: tail(0, 0), ram: tail(0, 0, 40) },
    values: { cpu: 20, ram: 40 },
    temps: [
      { id: 'cpu', label: 'CPU (Tctl)', c: 60, max: 95 },
      { id: 'board', label: 'Board', c: 40, max: null },
    ],
    volumes: [
      { mount: '/', total: 100, used: 50 },
      { mount: '/data', total: 100, used: 60 },
    ],
    ...over,
  }
}

describe('the health rules', () => {
  it('all normal: four checks, nothing found', () => {
    const r = checkHealth(input())
    expect(r.findings).toEqual([])
    expect(r.checks).toEqual([
      { key: 'cpu', label: 'CPU', value: '20%', level: 'ok' },
      { key: 'ram', label: 'Memory', value: '40%', level: 'ok' },
      { key: 'temp', label: 'Temperature', value: '60 °C', level: 'ok' },
      { key: 'space', label: 'Space', value: '60%', level: 'ok' },
    ])
    expect(headline(r.findings)).toBe('All normal')
  })

  it('the CPU warns after five minutes at or above 85 %, never for a moment', () => {
    const six = checkHealth(input({ series: { cpu: tail(36, 90) }, values: { cpu: 95 } }))
    expect(six.findings).toEqual([{ key: 'cpu', level: 'warning', text: 'CPU above 85% for 6 minutes' }])
    expect(headline(six.findings)).toBe('1 warning')
    // Four minutes is not yet a while.
    expect(checkHealth(input({ series: { cpu: tail(24, 90) }, values: { cpu: 95 } })).findings).toEqual([])
    // Back under the line now: no warning, whatever came before.
    expect(checkHealth(input({ series: { cpu: tail(60, 90) }, values: { cpu: 40 } })).findings).toEqual([])
    // A gap in the run starts it again.
    const broken: (number | null)[] = tail(60, 90)
    broken[N - 20] = null
    expect(checkHealth(input({ series: { cpu: broken }, values: { cpu: 95 } })).findings).toEqual([])
    // The newest slot not filled yet does not break it.
    const open = [...tail(31, 90).slice(0, N - 1), null]
    expect(checkHealth(input({ series: { cpu: open }, values: { cpu: 91 } })).findings).toHaveLength(1)
    // Without its history, a busy CPU is no warning.
    expect(checkHealth(input({ series: {}, values: { cpu: 100 } })).findings).toEqual([])
  })

  it('memory warns at 90 % held for a minute, and is critical from 97 %', () => {
    const warn = checkHealth(input({ series: { ram: tail(12, 93) }, values: { ram: 93 } }))
    expect(warn.findings).toEqual([{ key: 'ram', level: 'warning', text: 'Memory at 93% for 2 minutes' }])
    const crit = checkHealth(input({ series: { ram: tail(12, 98) }, values: { ram: 98 } }))
    expect(crit.findings[0]).toMatchObject({ level: 'danger' })
    expect(crit.checks[1]).toMatchObject({ level: 'danger' })
    expect(checkHealth(input({ series: { ram: tail(3, 95) }, values: { ram: 95 } })).findings).toEqual([])
  })

  it('a Mac with full memory is well until its kernel reports memory pressure', () => {
    const at = (mac: boolean, values: Record<string, number>) =>
      checkHealth(input({ mac, series: { ram: tail(12, 98) }, values: { ram: 98, ...values } })).findings.map(
        (f) => f.key,
      )
    expect(at(true, { 'psi.mem': 0 })).toEqual([])
    expect(at(true, { 'psi.mem': 50 })).toEqual(['ram'])
    expect(at(true, {})).toEqual(['ram'])
    // Linux, where 0 only means that no task stalled just now.
    expect(at(false, { 'psi.mem': 0 })).toEqual(['ram'])
  })

  it('a volume warns from 90 % full and is critical from 98 %', () => {
    const r = checkHealth(
      input({
        volumes: [
          { mount: '/', total: 100, used: 95 },
          { mount: '/data', total: 100, used: 50 },
        ],
      }),
    )
    expect(r.findings).toEqual([{ key: 'space:/', level: 'warning', text: '/ 95% full' }])
    // The live figure wins over the snapshot's.
    const live = checkHealth(input({ values: { 'space:/data': 99 } }))
    expect(live.findings).toEqual([{ key: 'space:/data', level: 'danger', text: '/data 99% full' }])
    expect(live.checks[3]).toMatchObject({ value: '99%', level: 'danger' })
  })

  it('a temperature warns within 5 °C of its own limit (90 °C without one), and is critical at it', () => {
    const near = checkHealth(input({ series: { 'temp:cpu': tail(6, 91) }, values: { 'temp:cpu': 91 } }))
    expect(near.findings).toEqual([
      { key: 'temp:cpu', level: 'warning', text: 'CPU (Tctl) at 91 °C, 4 °C under its limit' },
    ])
    const at = checkHealth(input({ series: { 'temp:cpu': tail(6, 96) }, values: { 'temp:cpu': 96 } }))
    expect(at.findings[0]).toMatchObject({ level: 'danger', text: 'CPU (Tctl) at 96 °C, at its limit' })
    // Without a limit of its own: 90 °C, then 100 °C. Without a history, the value alone.
    const board = checkHealth(input({ series: {}, values: { 'temp:board': 92 } }))
    expect(board.findings).toEqual([{ key: 'temp:board', level: 'warning', text: 'Board at 92 °C' }])
    expect(board.checks[2]).toMatchObject({ value: '92 °C', level: 'warning' })
    // A moment over the line is not a while.
    expect(checkHealth(input({ series: { 'temp:cpu': tail(2, 92) }, values: { 'temp:cpu': 92 } })).findings).toEqual([])
  })

  it('the critical ones first, and the headline counts both', () => {
    const r = checkHealth(
      input({
        series: { cpu: tail(40, 90), ram: tail(12, 99) },
        values: { cpu: 90, ram: 99, 'space:/': 92 },
      }),
    )
    expect(r.findings.map((f) => f.level)).toEqual(['danger', 'warning', 'warning'])
    expect(headline(r.findings)).toBe('1 critical · 2 warnings')
  })
})

describe('the Health widget', () => {
  const calm = snapshot({
    volumes: [
      { mount: '/', fs: 'ext4', total: 2000 * GB, used: 1000 * GB, available: 900 * GB },
      { mount: '/data', fs: 'xfs', total: 1000 * GB, used: 400 * GB, available: 600 * GB },
    ],
  })
  const calmHistory = { 'space:/data': Array.from({ length: 90 }, () => 40) }

  it('calm while all is well: what it checks, and green', async () => {
    const s = await start('health', { size: 'S', snapshot: calm, history: calmHistory })
    expect(s.histories[0].series).toEqual([
      'cpu',
      'ram',
      'psi.mem',
      'temp:cpu',
      'temp:nvme0',
      'temp:gpu:card1',
      'temp:mem0',
      'temp:board',
      'space:/',
      'space:/data',
    ])
    await s.host.emitObserved('system::on-sample', sample({ 'space:/data': 40 }))
    await s.host.settle()
    expect(s.host.prop('health-headline', 'text')).toBe('All normal')
    expect(s.host.prop('health-detail', 'text')).toBe('CPU, memory, temperature and space checked')
    expect(s.host.find('health-icon').props).toMatchObject({ name: 'shield-check', tone: 'success' })
    expect(s.host.prop('health', 'tone') ?? 'default').toBe('default')
    expect(s.host.findAll('health-checks')).toHaveLength(0)
    await resize(s, 'M')
    expect(s.host.findAll({ type: 'StatusDot' }).map((d) => d.props?.tone)).toEqual(['ok', 'ok', 'ok', 'ok'])
    expect(s.host.find('health-cpu').slots?.children.map((c) => c.props?.text)).toEqual([undefined, 'CPU', '10%'])
  })

  it('knows a Mac by its kernel', async () => {
    const full = { ...calmHistory, ram: Array.from({ length: 90 }, () => 95) }
    const headlineOf = async (kernel: string) => {
      const s = await start('health', {
        size: 'M',
        snapshot: { ...calm, host: { ...calm.host, kernel } },
        history: full,
      })
      await s.host.emitObserved('system::on-sample', sample({ ram: 95, 'psi.mem': 0, 'space:/data': 40 }))
      await s.host.settle()
      return s.host.prop('health-headline', 'text')
    }
    expect(await headlineOf('Darwin 25.1.0')).toBe('All normal')
    expect(await headlineOf('7.0.0-43-generic')).toBe('1 warning')
  })

  it('a CPU busy for minutes: one warning, and the frame says so', async () => {
    const busy = Array.from({ length: 90 }, (_, i) => (i >= 50 ? 93 : 30))
    const s = await start('health', { size: 'M', snapshot: calm, history: { ...calmHistory, cpu: busy } })
    await s.host.emitObserved('system::on-sample', sample({ cpu: 93, 'space:/data': 40 }))
    await s.host.settle()
    expect(s.host.prop('health-headline', 'text')).toBe('1 warning')
    expect(s.host.prop('health-detail', 'text')).toBe('CPU above 85% for 6 minutes')
    expect(s.host.prop('health', 'tone')).toBe('attention')
    expect(s.host.find('health-icon').props).toMatchObject({ name: 'triangle-alert', tone: 'warning' })
    expect(s.host.findAll({ type: 'StatusDot' }).map((d) => d.props?.tone)).toEqual(['warn', 'ok', 'ok', 'ok'])
  })

  it('a volume almost full is critical', async () => {
    const { host } = await start('health', { size: 'M' })
    await host.emitObserved('system::on-sample', sample({ 'space:/data': 99 }))
    await host.settle()
    expect(host.prop('health-headline', 'text')).toBe('1 critical')
    expect(host.prop('health-detail', 'text')).toBe('/data 99% full')
    expect(host.prop('health', 'tone')).toBe('danger')
    expect(host.find('health-icon').props).toMatchObject({ name: 'circle-alert' })
  })

  it('a worker that cannot answer says so until a sample comes', async () => {
    const { host } = await start('health', { snapshot: null, failHistory: true })
    expect(host.prop('health-error', 'text')).toMatch(/^Couldn't read/)
    await host.emitObserved('system::on-sample', sample({}))
    await host.settle()
    expect(host.prop('health-headline', 'text')).toBe('All normal')
  })
})
