import { start as open, series, snapshot } from '../../../../system/native-ui/test/fake'
import type { Sim, Stage } from '../stage'

type Series = Record<string, (number | null)[]>

/** A figure that wanders between two others, the same at the same moment: the history and the samples agree. */
const wander = (at: number, low: number, high: number, salt: number): number => {
  const t = at / 1000
  const s =
    Math.sin(t / 47 + salt) * 0.42 + Math.sin(t / 13 + salt * 2.1) * 0.33 + Math.sin(t / 5.3 + salt * 3.7) * 0.25
  return low + ((s + 1) / 2) * (high - low)
}
const LIVE: Record<string, [low: number, high: number, salt: number]> = {
  cpu: [9, 38, 0],
  ram: [47, 53, 1],
  load: [1.1, 3.4, 2],
  temp: [54, 66, 3],
  gpu: [4, 46, 4],
  'gpu:card1': [4, 46, 4],
  'net.rx': [20_000, 9_400_000, 5],
  'net.tx': [9_000, 1_300_000, 6],
  'disk.read': [0, 4_200_000, 7],
  'disk.write': [90_000, 6_100_000, 8],
  'power.cpu': [48, 92, 0],
  'power.gpu': [40, 160, 4],
}
const WINDOWS: Record<string, [step: number, points: number]> = {
  '1m': [1, 60],
  '15m': [10, 90],
  '1h': [60, 60],
  '24h': [900, 96],
}

export async function start(): Promise<Sim> {
  const { host } = await open('cpu')
  const stage = host as unknown as Stage
  /** Until when somebody compiles something. */
  let busy = 0
  const reading = (key: string, at: number): number | null => {
    const load = at < busy && at > busy - 20_000 ? 1 : 0
    const core = /^cpu:(\d+)$/.exec(key)
    if (core) return Math.min(100, wander(at, 2, 60, Number(core[1]) * 1.7) + load * 70)
    const live = LIVE[key]
    if (!live) return null
    const v = wander(at, ...live)
    if (!load) return v
    if (key === 'cpu') return Math.min(99, v + 58)
    if (key === 'load') return v + 11
    if (key === 'temp') return v + 17
    if (key === 'power.cpu') return v + 60
    return v
  }
  const still = series(1)
  const now = (key: string, at: number) => reading(key, at) ?? (still[key]?.[0] as number | null) ?? null
  const calls = stage.options.calls as Record<string, unknown>
  calls['system::snapshot'] = () => {
    const at = stage.clock
    const s = snapshot()
    return {
      ...s,
      at,
      cpu: { ...s.cpu, usage: now('cpu', at), cores: s.cpu.cores.map((_: number, i: number) => now(`cpu:${i}`, at)) },
    }
  }
  calls['system::history'] = ({ series: keys, window }: { series: string[]; window: string }) => {
    const [step, n] = WINDOWS[window] ?? [10, 90]
    const end = Math.floor(stage.clock / (step * 1000)) * step * 1000
    const out: Series = {}
    for (const key of keys) {
      if (!(key in still)) continue
      out[key] = Array.from({ length: n }, (_, i) => now(key, end - (n - 1 - i) * step * 1000))
    }
    return { window, step_s: step, end_at: end, series: out }
  }
  return {
    stage,
    acts: [
      {
        label: 'Compile something big',
        run: () => {
          busy = stage.clock + 20_000
        },
      },
    ],
    beat: {
      every: 1000,
      run: () => {
        const at = stage.clock
        return stage.emitObserved('system::on-sample', {
          at,
          values: Object.fromEntries(Object.keys(still).map((k) => [k, now(k, at)])),
        })
      },
    },
  }
}
