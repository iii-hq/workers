/**
 * Processes, iii workers, Containers and This machine in the test host:
 * the observables they follow (and only while visible), the rows per
 * size, bad entries skipped, a runtime that is not there, and the uptime
 * counting on.
 */
import { describe, expect, it } from 'vitest'
import { END, GB, type Json, resize, snapshot, start } from './fake'

const PROCESSES: Json = {
  at: END,
  processes: [
    { pid: 101, name: 'rust-analyzer', cpu: 143.2, mem: 2.1 * GB },
    { pid: 102, name: 'firefox', cpu: 12, mem: 3.5 * GB },
    { pid: 103, name: 'iii', cpu: 4.31, mem: 120_000_000 },
    { pid: 104, name: 'node', cpu: 30, mem: 800_000_000 },
    { pid: 105, name: 'postgres', cpu: 0.4, mem: 400_000_000 },
    { pid: 106, name: 'code', cpu: 8, mem: 1.2 * GB },
    { pid: 107, name: 'kworker', cpu: 1, mem: 0 },
    { pid: 108, name: 'claude', cpu: 22, mem: 600_000_000 },
    { pid: 109, name: 'tmux', cpu: 0.1, mem: 9_000_000 },
    ...Array.from({ length: 6 }, (_, i) => ({ pid: 200 + i, name: `worker-${i}`, cpu: 0.05, mem: 1_000_000 })),
    { pid: 'x', name: 'broken' },
    null,
  ],
}

const names = (host: Awaited<ReturnType<typeof start>>['host'], tag: string) =>
  (host.items(tag) as Json[]).map((i) => i.name)

describe('the Processes widget', () => {
  it('waits for the first scan, then the top by CPU: M 3 rows, L and XL what fits (11), XL with the PID', async () => {
    const s = await start('processes', { size: 'M' })
    const { host } = s
    expect([...host.subscriptions.values()].map((x) => x.fn)).toEqual(['system::on-processes'])
    expect(host.prop('processes-loading', 'text')).toBe('Reading the machine…')
    await host.emitObserved('system::on-processes', PROCESSES)
    await host.settle()
    expect(host.items('processes-table')).toEqual([
      { key: '101', name: 'rust-analyzer', cpu: '143%', mem: '2.1 GB', extra: '101', wide: false },
      { key: '104', name: 'node', cpu: '30%', mem: '800 MB', extra: '104', wide: false },
      { key: '108', name: 'claude', cpu: '22%', mem: '600 MB', extra: '108', wide: false },
    ])
    expect(host.prop('processes', 'subtitle')).toBe('By CPU')
    await resize(s, 'L')
    expect(host.items('processes-table')).toHaveLength(11)
    await resize(s, 'XL')
    expect(host.items('processes-table')).toHaveLength(11)
    expect((host.items('processes-table') as Json[])[0]).toMatchObject({ wide: true })
    const head = (host.find('processes-head').slots?.children ?? []).map((t) => t.props?.text)
    expect(head).toEqual(['NAME', 'PID', 'CPU', 'MEMORY'])
    expect((host.items('processes-table') as Json[]).map((i) => i.cpu)).toEqual([
      '143%',
      '30%',
      '22%',
      '12%',
      '8%',
      '4.3%',
      '1%',
      '0.4%',
      '0.1%',
      '0.1%',
      '0.1%',
    ])
  })

  it('by memory', async () => {
    const { host } = await start('processes', { size: 'M', params: { sort: 'memory' } })
    await host.emitObserved('system::on-processes', PROCESSES)
    await host.settle()
    expect(names(host, 'processes-table')).toEqual(['firefox', 'rust-analyzer', 'code'])
    expect(host.prop('processes', 'subtitle')).toBe('By memory')
    expect(host.widgetForm('processes', 'M')).toEqual(['sort'])
  })
})

describe('the iii workers widget', () => {
  it("each worker's CPU and memory by CPU, with the totals", async () => {
    const s = await start('workers', { size: 'L' })
    const { host } = s
    await host.emitObserved('system::on-workers', {
      at: END,
      workers: [
        { name: 'system', pids: [10], cpu: 0.2, mem: 9_000_000 },
        { name: 'harness', pids: [11, 12, 13], cpu: 31, mem: 1.4 * GB },
        { name: 'tmux', pids: 2, cpu: 3, mem: 40_000_000 },
        { name: '', cpu: 99 },
      ],
    })
    await host.settle()
    expect(names(host, 'workers-table')).toEqual(['harness', 'tmux', 'system'])
    expect(host.prop('workers', 'badge')).toBe('3')
    expect(host.prop('workers', 'subtitle')).toBe('34% CPU · 1.4 GB')
    await resize(s, 'XL')
    expect((host.items('workers-table') as Json[]).map((i) => i.extra)).toEqual(['3', '2', '1'])
  })

  it('none running says so', async () => {
    const { host } = await start('workers')
    await host.emitObserved('system::on-workers', { at: END, workers: [] })
    await host.settle()
    expect(host.prop('workers-empty-title', 'text')).toBe('No workers')
  })
})

describe('the Containers widget', () => {
  it('how many run, and each one by CPU', async () => {
    const { host } = await start('containers', { size: 'M' })
    await host.emitObserved('system::on-containers', {
      at: END,
      containers: [
        { id: 'aaaaaaaaaaaa1111', name: 'postgres', cpu: 1.5, mem: 300_000_000 },
        { id: 'bbbbbbbbbbbb2222', name: 'redis', cpu: 0.3, mem: 20_000_000 },
        { id: 'cccccccccccc3333', cpu: 12, mem: 1 * GB },
      ],
    })
    await host.settle()
    expect(host.prop('containers', 'subtitle')).toBe('3 containers running')
    expect(names(host, 'containers-table')).toEqual(['cccccccccccc', 'postgres', 'redis'])
  })

  it('no runtime, or nothing running, says so', async () => {
    const away = await start('containers')
    await away.host.emitObserved('system::on-containers', { at: END, containers: [], unsupported: true })
    await away.host.settle()
    expect(away.host.prop('containers-empty-title', 'text')).toBe('No container runtime')
    expect(away.host.prop('containers', 'subtitle')).toBeUndefined()
    const idle = await start('containers')
    await idle.host.emitObserved('system::on-containers', { at: END, containers: [] })
    await idle.host.settle()
    expect(idle.host.prop('containers-empty-title', 'text')).toBe('No containers running')
  })
})

describe('the This machine widget', () => {
  it('M: which machine this is; L its kernel, memory and GPUs too', async () => {
    const s = await start('host', { size: 'M' })
    const { host } = s
    expect(host.subscriptions.size).toBe(0)
    expect(host.prop('host-name', 'text')).toBe('workstation')
    expect(host.prop('host-os', 'text')).toBe('Ubuntu 26.04.1 LTS · x86_64')
    expect(host.prop('host-uptime', 'text')).toBe('Up 15 d 19 h')
    expect(host.prop('host-cpu', 'text')).toBe('AMD Ryzen 7 9800X3D · 16 threads')
    expect(host.prop('host-facts', 'visible')).toBe(false)
    await resize(s, 'L')
    const facts = (host.find('host-facts').slots?.children ?? []).map((r) =>
      (r.slots?.children ?? []).map((t) => t.props?.text),
    )
    expect(facts).toEqual([
      ['KERNEL', '7.0.0-43-generic'],
      ['MEMORY', '64 GB · 8.0 GB swap'],
      ['GPUS', 'AMD Radeon RX 9070 · AMD Radeon 610M'],
      ['STORAGE', '3.0 TB in 2 volumes'],
      ['DISKS', 'nvme0n1 · sda'],
      ['NETWORK', 'enp8s0'],
    ])
  })

  it('the uptime counts on by the minute while visible', async () => {
    const { host } = await start('host', { snapshot: snapshot({ host: { ...snapshot().host, uptime_s: 3_540 } }) })
    expect(host.prop('host-uptime', 'text')).toBe('Up 59 min')
    await host.tick(60_000)
    await host.settle()
    expect(host.prop('host-uptime', 'text')).toBe('Up 1 h 0 min')
  })

  it('says it runs in a container', async () => {
    const { host } = await start('host', {
      size: 'L',
      snapshot: snapshot({ host: { ...snapshot().host, virtual: 'container' }, gpus: [] }),
    })
    const facts = (host.find('host-facts').slots?.children ?? []).map((r) => r.slots?.children[1].props?.text)
    expect(facts).toEqual([
      '7.0.0-43-generic',
      '64 GB · 8.0 GB swap',
      '3.0 TB in 2 volumes',
      'nvme0n1 · sda',
      'enp8s0',
      'a container',
    ])
  })

  it('a worker that cannot answer says so, and tries again', async () => {
    const s = await start('host', { snapshot: null })
    expect(s.host.prop('host-error', 'text')).toMatch(/^Couldn't read the machine/)
    expect(s.snapshots).toBe(1)
    await s.host.tick(15_000)
    await s.host.settle()
    expect(s.snapshots).toBe(2)
  })
})
