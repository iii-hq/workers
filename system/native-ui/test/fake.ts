/**
 * A fake system worker for the widgets' tests: a workstation's snapshot
 * (two GPUs, sensors with and without a limit, fans, power, PSI, a battery,
 * an NVMe drive), a history for any series it has, the `param.from`
 * functions, and a test host mounting one widget in a cell.
 */
import { createTestHost, type TestHost } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'

export type Json = Record<string, any>
export type Size = 'S' | 'M' | 'L' | 'XL'

export const GB = 1_000_000_000
export const STEP = 10_000
export const END = Math.floor(Date.now() / STEP) * STEP

/** The cells of the web host (`WIDGET_BOX`): what a host sends as the box. */
export const BOX: Record<Size, { w: number; h: number }> = {
  S: { w: 170, h: 170 },
  M: { w: 352, h: 170 },
  L: { w: 352, h: 352 },
  XL: { w: 716, h: 352 },
}

export function snapshot(overrides: Json = {}): Json {
  return {
    at: END,
    host: {
      name: 'workstation',
      os: 'Ubuntu 26.04.1 LTS',
      kernel: '7.0.0-43-generic',
      arch: 'x86_64',
      uptime_s: 15 * 86_400 + 19 * 3_600,
    },
    cpu: {
      model: 'AMD Ryzen 7 9800X3D',
      threads: 16,
      usage: 21,
      mhz: 5224,
      load: [1.72, 1.4, 2.54],
      cores: [100, 12, 30, 8, 5, 64, 20, 18, 3, 2, 9, 40, 22, 11, 7, 6],
    },
    memory: { total: 64 * GB, used: 32 * GB, available: 32 * GB, swap_total: 8 * GB, swap_used: 0 },
    temps: [
      { id: 'cpu', label: 'CPU (Tctl)', c: 61.5, max: 95 },
      { id: 'nvme0', label: 'NVMe (Composite)', c: 44.9, max: 84.85 },
      { id: 'gpu:card1', label: 'GPU (junction)', c: 52, max: 110 },
      { id: 'mem0', label: 'Memory', c: 48, max: null },
      { id: 'board', label: 'Board', c: 38, max: null },
    ],
    gpus: [
      { id: 'card1', name: 'AMD Radeon RX 9070', busy: 23, vram_used: 2.4 * GB, vram_total: 16 * GB, c: 52 },
      { id: 'card2', name: 'AMD Radeon 610M', busy: 1, vram_used: 0.5 * GB, vram_total: 2 * GB, c: 40 },
    ],
    disks: [
      { id: 'nvme0n1', read_bps: 8_900, write_bps: 1_000, busy: 0.4 },
      { id: 'sda', read_bps: 0, write_bps: 0, busy: 0 },
    ],
    volumes: [
      { mount: '/', fs: 'ext4', total: 2000 * GB, used: 1000 * GB, available: 900 * GB, level: 'ok' },
      { mount: '/data', fs: 'xfs', total: 1000 * GB, used: 950 * GB, available: 50 * GB, level: 'warning' },
    ],
    net: [{ id: 'enp8s0', rx_bps: 12_400, tx_bps: 3_100 }],
    net_virtual: ['docker0'],
    fans: [
      { id: 'cpu_fan', label: 'CPU fan', rpm: 1240 },
      { id: 'gpu1', label: 'GPU fan', rpm: 0 },
    ],
    power: [
      { id: 'gpu:card1', label: 'AMD Radeon RX 9070', w: 84 },
      { id: 'gpu:card2', label: 'AMD Radeon 610M', w: 6 },
      { id: 'cpu', label: 'CPU package', w: 65 },
    ],
    pressure: { cpu: 3.2, mem: 0.5, io: 12 },
    battery: { pct: 82, state: 'charging', time_s: 52 * 60, health_pct: 91, cycles: 412 },
    ssd: [
      {
        id: 'nvme0',
        model: 'Samsung 990 PRO 2TB',
        wear_pct: 3,
        written_bytes: 41 * 1000 * GB,
        errors: 0,
        power_on_h: 8213,
        c: 44,
      },
    ],
    ...overrides,
  }
}

const flat = (n: number, v: number) => Array.from({ length: n }, () => v)
const ramp = (n: number, from: number, by: number) => Array.from({ length: n }, (_, i) => from + i * by)

/** Every series this machine has (lacking those under `lacks`), `n` points. */
export function series(n: number, lacks: readonly string[] = []): Record<string, (number | null)[]> {
  const s = snapshot()
  const all: Record<string, (number | null)[]> = {
    cpu: ramp(n, 10, 0.5),
    ram: flat(n, 50),
    swap: flat(n, 0),
    load: flat(n, 1.5),
    temp: flat(n, 60),
    gpu: ramp(n, 5, 0.1),
    vram: flat(n, 15),
    'gpu:card1': ramp(n, 5, 0.1),
    'vram:card1': flat(n, 15),
    'gpu:card2': flat(n, 1),
    'vram:card2': flat(n, 25),
    'disk.read': flat(n, 8_900),
    'disk.write': flat(n, 1_000),
    'disk.read:nvme0n1': flat(n, 8_900),
    'disk.write:nvme0n1': flat(n, 1_000),
    'net.rx': flat(n, 10_000),
    'net.tx': flat(n, 2_000),
    'net.rx:enp8s0': flat(n, 10_000),
    'net.tx:enp8s0': flat(n, 2_000),
    space: flat(n, 51),
    'space:/': flat(n, 50),
    'space:/data': flat(n, 95),
    'power.gpu': flat(n, 90),
    'power.gpu:card1': ramp(n, 60, 1),
    'power.gpu:card2': flat(n, 6),
    'power.cpu': flat(n, 65),
    'psi.cpu': flat(n, 3),
    'psi.mem': flat(n, 0.5),
    'psi.io': flat(n, 12),
    battery: ramp(n, 60, 0.2),
  }
  for (let i = 0; i < 16; i++) all[`cpu:${i}`] = flat(n, s.cpu.cores[i])
  for (const t of s.temps) all[`temp:${t.id}`] = flat(n, t.c)
  for (const f of s.fans) all[`fan:${f.id}`] = flat(n, f.rpm)
  for (const k of Object.keys(all)) if (lacks.some((p) => k === p || k.startsWith(p))) delete all[k]
  return all
}

export interface FakeOptions {
  size?: Size
  params?: Json
  /** Replaces the snapshot; null: `system::snapshot` fails. */
  snapshot?: Json | null
  /** Series prefixes this machine lacks (`gpu`, `power`, `psi`, `battery`, `fan`). */
  lacks?: string[]
  failHistory?: boolean
  /** Replaces series of the history by key. */
  history?: Record<string, (number | null)[]>
  env?: Json
}

export interface Started {
  host: TestHost
  inst: number
  histories: Json[]
  snapshots: number
}

const WINDOW_POINTS: Record<string, [number, number]> = {
  '1m': [1, 60],
  '15m': [10, 90],
  '1h': [60, 60],
  '24h': [900, 96],
}

/** A test host with the fake worker, and widget `id` mounted at `size` (default M). */
export async function start(id: string, o: FakeOptions = {}): Promise<Started> {
  const histories: Json[] = []
  let snapshots = 0
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'system',
    catalog: 4,
    env: o.env,
    calls: {
      'system::snapshot': () => {
        snapshots++
        if (o.snapshot === null) throw new Error('the worker is away')
        return o.snapshot ?? snapshot()
      },
      'system::history': (payload) => {
        const { series: keys, window } = payload as { series: string[]; window: string }
        histories.push(payload as Json)
        if (o.failHistory) throw new Error('the worker is away')
        const [step, n] = WINDOW_POINTS[window] ?? [10, 90]
        const have = { ...series(n, o.lacks), ...(o.history ?? {}) }
        return {
          window,
          step_s: step,
          end_at: END,
          series: Object.fromEntries(keys.filter((k) => k in have).map((k) => [k, have[k]])),
        }
      },
      'system::volumes': { options: [{ value: '/', label: '/' }] },
      // As the worker answers: the "every one" or "automatic" choice first, its value empty.
      'system::gpus': {
        options: [
          { value: '', label: 'Automatic' },
          { value: 'card1', label: 'AMD Radeon RX 9070' },
          { value: 'card2', label: 'AMD Radeon 610M' },
        ],
      },
      'system::interfaces': {
        options: [
          { value: '', label: 'All interfaces' },
          { value: 'enp8s0', label: 'enp8s0' },
        ],
      },
      'system::disks': {
        options: [
          { value: '', label: 'All disks' },
          { value: 'nvme0n1', label: 'nvme0n1' },
          { value: 'sda', label: 'sda' },
        ],
      },
      'system::sensors': { options: [{ value: 'cpu', label: 'CPU (Tctl)' }] },
    },
  })
  const size = o.size ?? 'M'
  const inst = await host.mountWidget(id, o.params ?? {}, { size, ...BOX[size] })
  await host.settle()
  return {
    host,
    inst,
    histories,
    get snapshots() {
      return snapshots
    },
  }
}

/** A sample of every series's newest value (the history's), with `values` over it. */
export function sample(values: Json = {}, at = END + STEP + 500, lacks: string[] = []): Json {
  const all = series(1, lacks)
  const base = Object.fromEntries(Object.entries(all).map(([k, v]) => [k, v[0]]))
  return { at, values: { ...base, ...values } }
}

/** Mounted at `size` again, in place. */
export async function resize(s: Started, size: Size) {
  await s.host.resizeWidget(s.inst, { size, ...BOX[size] })
  await s.host.settle()
}

/** The most Stats any Row holds. */
export function statsPerRow(host: TestHost): number {
  let most = 0
  for (const row of host.findAll({ type: 'Row' })) {
    const n = (row.slots?.children ?? []).filter((c) => c.type === 'Stat').length
    most = Math.max(most, n)
  }
  return most
}
