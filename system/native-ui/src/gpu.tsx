/**
 * GPU (how busy one GPU is, its memory, temperature and power) and Power
 * (the watts the GPUs and, when the worker may read it, the CPU draw, with
 * the window's peak). Both follow `system::on-sample` and read 15 minutes
 * of history for their backdrops.
 */
import { Column, createMemo, defineWidget, param, Show, useWidget, Widget } from '@iii-dev/native-ui'
import {
  bytes,
  bytesText,
  celsius,
  clock,
  joined,
  pct,
  pointTime,
  type Snapshot,
  sameList,
  summary,
  tempLimits,
  watts,
} from './data'
import { type Feed, useMachine } from './follow'
import { Missing, Ready, type Tile, Tiles } from './ui'

// ── GPU ─────────────────────────────────────────────────────────────────────

/** The GPU a widget shows: the chosen one, else the one the unsuffixed series follow (the most memory). */
function pickGpu(s: Snapshot | null, id: string) {
  const all = s?.gpus ?? []
  if (id) return all.find((g) => g.id === id) ?? null
  return [...all].sort((a, b) => (b.vram_total ?? 0) - (a.vram_total ?? 0))[0] ?? null
}

/** Its temperature sensor, `gpu:<id>` (series `temp:gpu:<id>`), when the snapshot lists one. */
function gpuSensor(s: Snapshot | null, id: string | undefined) {
  if (!s || !id) return null
  return (s.temps ?? []).find((t) => t?.id === `gpu:${id}`) ?? null
}

/**
 * Its power series. `power.gpu` is the sum of every GPU, so a GPU of several reads `power.gpu:<id>`; the
 * sum stands for it only when it is the only one (or before the snapshot names it).
 */
function powerKey(s: Snapshot | null, chosen: string): string {
  if (chosen) return `power.gpu:${chosen}`
  const card = pickGpu(s, '')
  return card && (s?.gpus.length ?? 0) > 1 ? `power.gpu:${card.id}` : 'power.gpu'
}

export const gpu = defineWidget({
  title: 'GPU',
  icon: 'gpu',
  blurb: 'How busy a GPU is, its memory, temperature and power',
  sizes: ['S', 'M', 'L'],
  params: {
    gpu: param.from('system::gpus', { label: 'GPU' }),
  },
  view: GpuView,
})

function GpuView() {
  const w = useWidget<typeof gpu>()
  const id = () => w.params().gpu
  const key = (base: string) => (id() ? `${base}:${id()}` : base)
  const sensorOf = (f: Feed) => gpuSensor(f.snapshot(), pickGpu(f.snapshot(), id())?.id)
  const feed = useMachine({
    // The temperature's series is known once the snapshot names the sensor.
    series: (f) => {
      if (!f.snapshot() && !f.error()) return null
      const t = sensorOf(f)
      return [key('gpu'), key('vram'), powerKey(f.snapshot(), id()), ...(t ? [`temp:${t.id}`] : [])]
    },
    snapshot: true,
    // The temperature without a sensor of its own, and VRAM's total.
    refresh: 10,
  })
  const card = () => pickGpu(feed.snapshot(), id())
  const sensor = () => sensorOf(feed)
  const watt = () => powerKey(feed.snapshot(), id())
  const temp = () => {
    const t = sensor()
    return (t ? feed.now(`temp:${t.id}`) : null) ?? card()?.c ?? null
  }
  const vram = (): [string, string] => {
    const share = feed.now(key('vram'))
    const total = card()?.vram_total
    if (share === null || !total) return [pct(share), '%']
    const [v, u] = bytes((share / 100) * total)
    return [v, `${u} of ${bytesText(total)}`]
  }
  const tile = (k: string): Tile => {
    switch (k) {
      case 'busy':
        return {
          key: k,
          label: 'Busy',
          value: [pct(feed.now(key('gpu'))), '%'],
          hue: 'teal',
          series: feed.points(key('gpu')),
        }
      case 'vram':
        return { key: k, label: 'VRAM', value: vram(), hue: 'purple', series: feed.points(key('vram')) }
      case 'temp': {
        const t = temp()
        const lim = tempLimits(sensor()?.max)
        return {
          key: k,
          label: 'Temperature',
          value: celsius(t),
          hue: t !== null && t >= lim.danger ? 'rose' : 'amber',
          series: sensor() ? feed.points(`temp:${sensor()?.id}`) : null,
        }
      }
      default:
        return {
          key: k,
          label: 'Power',
          value: watts(feed.now(watt())),
          hue: 'green',
          series: feed.points(watt()),
        }
    }
  }
  const keys = createMemo(
    () => {
      if (w.size() === 'S') return ['busy']
      if (w.size() === 'M') return ['busy', 'vram']
      const out = ['busy', 'vram']
      if (temp() !== null) out.push('temp')
      if (feed.reports(watt()) && feed.now(watt()) !== null) out.push('power')
      return out
    },
    [],
    sameList,
  )
  const gone = () => feed.snapshot() !== null && card() === null

  return (
    <Widget subtitle={card()?.name} open="root" testTag="gpu">
      <Ready tag="gpu" ready={feed.any()} error={feed.error()}>
        <Show
          when={!gone()}
          fallback={
            id() ? (
              <Missing
                tag="gpu"
                icon="gpu"
                title="GPU not found"
                text={`${id()} is not on this machine anymore: pick another in the widget's settings.`}
                brief={`${id()} is gone: pick another.`}
              />
            ) : (
              <Missing
                tag="gpu"
                icon="gpu"
                title="No GPU"
                text="The worker finds no GPU it can read on this machine."
                brief="None the worker can read."
              />
            )
          }
        >
          <Column gap={8} weight={1} testTag="gpu-stats">
            <Tiles tag="gpu" keys={keys()} tile={tile} per={2} />
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Power ───────────────────────────────────────────────────────────────────

export const power = defineWidget({
  title: 'Power',
  icon: 'zap',
  blurb: 'The watts the GPUs draw, and the CPU when the worker may read it, with the peak',
  sizes: ['S', 'M', 'L'],
  view: PowerView,
})

interface Source {
  /** `gpu`, `cpu`, `gpu:<id>`: the series is `power.<key>`. */
  key: string
  label: string
}

function PowerView() {
  const w = useWidget<typeof power>()
  const feed = useMachine({
    // Each source's series is known once the snapshot lists them.
    series: (f) => {
      if (!f.snapshot() && !f.error()) return null
      const each = (f.snapshot()?.power ?? []).filter((p) => p && typeof p.id === 'string').map((p) => `power.${p.id}`)
      return [...new Set(['power.gpu', 'power.cpu', ...each])]
    },
    snapshot: true,
    refresh: 60,
  })
  const has = (k: string) => feed.now(k) !== null || feed.points(k).some((v) => v !== null)
  // S and M: the GPUs together, then the CPU; L: each GPU on its own when there are several.
  const sources = createMemo(
    () => {
      const out: Source[] = []
      const gpus = (feed.snapshot()?.power ?? []).filter((p) => p?.id?.startsWith('gpu:'))
      if (w.size() === 'L' && gpus.length > 1) {
        for (const p of gpus) if (has(`power.${p.id}`)) out.push({ key: p.id, label: p.label || p.id })
      } else if (has('power.gpu')) out.push({ key: 'gpu', label: gpus.length > 1 ? 'GPUs' : 'GPU' })
      if (has('power.cpu')) out.push({ key: 'cpu', label: 'CPU' })
      return out.slice(0, w.size() === 'S' ? 1 : w.size() === 'M' ? 2 : 4)
    },
    [],
    { equals: (a, b) => a.length === b.length && a.every((x, i) => x.key === b[i].key && x.label === b[i].label) },
  )
  const byKey = () => new Map(sources().map((s) => [s.key, s]))
  const detail = (k: string, long: boolean) => {
    const h = feed.history()
    const p = feed.points(k)
    const s = summary(p)
    if (!h || s.peak === null) return undefined
    const peak = `peak ${joined(watts(s.peak))}`
    return long ? `avg ${joined(watts(s.avg))} · ${peak} at ${clock(pointTime(h, s.at, p.length))}` : peak
  }
  const tile = (k: string): Tile => ({
    key: k,
    label: byKey().get(k)?.label ?? k,
    value: watts(feed.now(`power.${k}`)),
    hue: k === 'cpu' ? 'blue' : 'green',
    detail: detail(`power.${k}`, sources().length === 1 && w.size() !== 'S'),
    series: feed.points(`power.${k}`),
  })
  const total = () => sources().reduce((acc, s) => acc + (feed.now(`power.${s.key}`) ?? 0), 0)

  return (
    <Widget
      subtitle={w.size() === 'S' ? undefined : 'Last 15 min'}
      badge={sources().length > 1 ? joined(watts(total())) : undefined}
      open="root"
      testTag="power"
    >
      <Ready tag="power" ready={feed.history() !== null || Object.keys(feed.values()).length > 0} error={feed.error()}>
        <Show
          when={sources().length > 0}
          fallback={
            <Missing
              tag="power"
              icon="zap"
              title="No power readings"
              text="The worker reads a GPU's watts from its driver, and the CPU's only when it runs as root."
              brief="A GPU's driver, or root for the CPU."
            />
          }
        >
          <Column gap={8} weight={1} testTag="power-stats">
            <Tiles
              tag="power"
              keys={sources().map((s) => s.key)}
              tile={tile}
              per={w.size() === 'L' && sources().length > 2 ? 2 : w.size() === 'L' ? 1 : 2}
            />
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}
