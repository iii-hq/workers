/**
 * The system worker's native app for the iii app: the System page. The
 * host, its OS and uptime; a CPU chart with the GPU as a second line and
 * the 85 % line; tiles with sparklines for memory, temperature, GPU, disk
 * and network; the volumes; a window picker (1 min, 15 min, 1 h, 24 h)
 * that re-reads `system::history`. While the page is visible it observes
 * `system::on-sample`, which the worker then sends every second.
 * Published by src/native_ui.rs as system/native.js; catalogue 3 (Chart,
 * Stat, Meter).
 *
 * The widgets for the iii app's Home (catalogue 4, declared with the page
 * below; each widget carries its own catalogue): Machine (src/machine.tsx),
 * and one per figure the worker measures: GPU and Power (src/gpu.tsx),
 * Temperatures and Fans (src/sensors.tsx), Traffic, Volumes and SSD health
 * (src/storage.tsx), Health (src/health.tsx), Load, Cores and Pressure
 * (src/cpu.tsx), This machine and Battery (src/host.tsx), Processes, iii
 * workers and Containers (src/tables.tsx). They share the follow logic of
 * src/follow.ts. The worker leaves out of its descriptor the ones whose
 * hardware the machine lacks.
 */

import {
  Button,
  Chart,
  type ChartSeries,
  Column,
  createEffect,
  createMemo,
  createSignal,
  defineApp,
  For,
  type Hue,
  iii,
  type JSX,
  Meter,
  onCleanup,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Stat,
  Text,
} from '@iii-dev/native-ui'
import { cores, load, pressure } from './cpu'
import {
  bytesText,
  type History,
  KEYS,
  labels,
  latest,
  pct,
  rate,
  rateText,
  roll,
  type Sample,
  type Snapshot,
  sum,
  uptime,
  WINDOWS,
} from './data'
import { gpu, power } from './gpu'
import { health } from './health'
import { battery, host } from './host'
import { machine } from './machine'
import { fans, temps } from './sensors'
import { ssd, traffic, volumes } from './storage'
import { containers, processes, workers } from './tables'

const CPU_LINE = 85

function Section(props: { title: string; children: JSX.Element }) {
  return (
    <Column gap={8}>
      <Text role="micro" tone="muted">
        {props.title}
      </Text>
      {props.children}
    </Column>
  )
}

interface Tile {
  key: string
  label: string
  icon: string
  hue: Hue
  value: string
  unit: string
  detail: string
  series: (number | null)[]
}

function chunk<T>(items: T[], size: number): T[][] {
  const out: T[][] = []
  for (let i = 0; i < items.length; i += size) out.push(items.slice(i, i + size))
  return out
}

function Root() {
  const [snapshot, setSnapshot] = createSignal<Snapshot | null>(null)
  const [history, setHistory] = createSignal<History | null>(null)
  const [values, setValues] = createSignal<Record<string, number>>({})
  const [windowIdx, setWindowIdx] = createSignal(1)
  const [error, setError] = createSignal('')
  // Samples averaged into the newest point so far.
  let open = 1
  // Bumped on each read, so an older answer never overwrites a newer one.
  let generation = 0

  const loadHistory = async () => {
    const mine = ++generation
    const window = WINDOWS[windowIdx()].name
    try {
      const h = await iii.call<History>('system::history', { series: [...KEYS], window }, { timeoutMs: 10_000 })
      if (mine !== generation) return
      open = 1
      setHistory(h)
      setError('')
    } catch (e) {
      if (mine === generation) setError(`Couldn't read the history: ${(e as Error).message ?? e}`)
    }
  }

  const loadSnapshot = async () => {
    try {
      setSnapshot(await iii.call<Snapshot>('system::snapshot', {}, { timeoutMs: 10_000 }))
    } catch (e) {
      setError(`Couldn't read the machine: ${(e as Error).message ?? e}`)
    }
  }

  const onSample = (sample: Sample) => {
    if (!sample || typeof sample.at !== 'number' || typeof sample.values !== 'object') return
    setValues(sample.values)
    const h = history()
    if (h) {
      const next = roll(h, sample, open)
      open = next.open
      if (next.history !== h) setHistory(next.history)
    }
  }

  // Observe while visible; read once the observer is active, so no sample
  // falls between the read and the first event.
  createEffect(() => {
    if (!iii.env.visible) return
    const sub = iii.on<Sample>('system::on-sample', {}, onSample)
    onCleanup(sub)
    void sub.ready.then(
      () => Promise.all([loadSnapshot(), loadHistory()]),
      (e: Error) => setError(`Couldn't follow the machine: ${e.message ?? e}`),
    )
  })

  const pick = (i: number) => {
    if (i === windowIdx()) return
    setWindowIdx(i)
    void loadHistory()
  }

  const series = (key: string) => history()?.series[key] ?? []
  const now = (key: string) => values()[key] ?? latest(series(key))
  const hasGpu = () => (snapshot()?.gpus.length ?? 0) > 0

  const chartSeries = createMemo<ChartSeries>(() => (hasGpu() ? [series('cpu'), series('gpu')] : series('cpu')))

  const tiles = createMemo<Tile[]>(() => {
    const s = snapshot()
    const out: Tile[] = []
    const ram = now('ram')
    out.push({
      key: 'memory',
      label: 'Memory',
      icon: 'layers',
      hue: 'purple',
      value: pct(ram),
      unit: '%',
      detail: s ? `${bytesText(((ram ?? 0) / 100) * s.memory.total)} of ${bytesText(s.memory.total)}` : '',
      series: series('ram'),
    })
    const cpuTemp = s?.temps.find((t) => t.id === 'cpu')
    if (cpuTemp || now('temp') !== null) {
      out.push({
        key: 'temp',
        label: 'Temperature',
        icon: 'flame',
        hue: 'amber',
        value: pct(now('temp')),
        unit: '°C',
        detail: cpuTemp?.label ?? 'CPU',
        series: series('temp'),
      })
    }
    if (s && s.gpus.length > 0) {
      const g = s.gpus[0]
      const vram = values().vram
      out.push({
        key: 'gpu',
        label: 'GPU',
        icon: 'monitor',
        hue: 'teal',
        value: pct(now('gpu')),
        unit: '%',
        detail: typeof vram === 'number' ? `VRAM ${pct(vram)} % · ${g.name}` : g.name,
        series: series('gpu'),
      })
    }
    const read = now('disk.read') ?? 0
    const write = now('disk.write') ?? 0
    const [diskValue, diskUnit] = rate(read + write)
    out.push({
      key: 'disk',
      label: 'Disk',
      icon: 'hard-drive',
      hue: 'green',
      value: diskValue,
      unit: diskUnit,
      detail: `Read ${rateText(read)} · write ${rateText(write)}`,
      series: sum(series('disk.read'), series('disk.write')),
    })
    const rx = now('net.rx') ?? 0
    const tx = now('net.tx') ?? 0
    const [netValue, netUnit] = rate(rx + tx)
    out.push({
      key: 'net',
      label: 'Network',
      icon: 'arrow-up-down',
      hue: 'blue',
      value: netValue,
      unit: netUnit,
      detail: `In ${rateText(rx)} · out ${rateText(tx)}`,
      series: sum(series('net.rx'), series('net.tx')),
    })
    return out
  })

  const rows = createMemo(() => chunk(tiles(), iii.env.windowClass === 'wide' ? 5 : 2))

  const subtitle = () => {
    const s = snapshot()
    return s ? s.host.name : 'This machine'
  }

  return (
    <Page title="System" subtitle={subtitle()}>
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Show when={snapshot()}>
            {(s) => (
              <Column gap={2} testTag="host">
                <Text role="strong">{`${s().host.os} · ${s().host.kernel} · ${s().host.arch}`}</Text>
                <Text tone="secondary" testTag="uptime">
                  {`Up ${uptime(s().host.uptime_s)} · ${s().cpu.model} · ${s().cpu.threads} threads`}
                </Text>
                <Text tone="muted" role="small" testTag="load">
                  {`Load ${(s().cpu.load ?? []).map((l) => l.toFixed(2)).join(' · ')}${
                    s().host.virtual ? ` · in a ${s().host.virtual}` : ''
                  }`}
                </Text>
              </Column>
            )}
          </Show>
          <Text testTag="error" tone="danger" visible={error() !== ''}>
            {error()}
          </Text>
          <Button testTag="retry" kind="outline" visible={error() !== ''} onPress={() => void loadHistory()}>
            Retry
          </Button>
          <Segmented testTag="window" options={WINDOWS.map((w) => w.label)} selected={windowIdx()} onSelect={pick} />
          <Section title={hasGpu() ? 'CPU AND GPU' : 'CPU'}>
            <Chart
              testTag="cpu-chart"
              kind="line"
              height={160}
              series={chartSeries()}
              hues={hasGpu() ? ['blue', 'teal'] : ['blue']}
              legend={hasGpu() ? ['CPU', 'GPU'] : ['CPU']}
              labels={history() ? labels(history() as History) : []}
              min={0}
              max={100}
              thresholds={[{ value: CPU_LINE, tone: 'warning', label: `${CPU_LINE}%` }]}
              axes
              unit="%"
            />
          </Section>
          <For each={rows()}>
            {(row) => (
              <Row gap={12}>
                <For each={row}>
                  {(tile) => (
                    <Stat
                      testTag={`stat-${tile.key}`}
                      weight={1}
                      label={tile.label}
                      value={tile.value}
                      unit={tile.unit}
                      icon={tile.icon}
                      hue={tile.hue}
                      detail={tile.detail}
                      series={tile.series}
                    />
                  )}
                </For>
              </Row>
            )}
          </For>
          <Show when={(snapshot()?.volumes.length ?? 0) > 0}>
            <Section title="VOLUMES">
              <For each={snapshot()?.volumes ?? []}>
                {(v) => {
                  const live = () => values()[`space:${v.mount}`]
                  const share = () => live() ?? (v.used / Math.max(1, v.used + v.available)) * 100
                  const hue = (): Hue => (share() >= 90 ? 'rose' : share() >= 75 ? 'amber' : 'blue')
                  return (
                    <Column gap={4} testTag={`volume-${v.mount}`}>
                      <Row gap={8}>
                        <Text role="strong" weight={1}>
                          {v.mount}
                        </Text>
                        <Text tone="muted">
                          {`${v.fs} · ${bytesText(v.used)} of ${bytesText(v.used + v.available)}`}
                        </Text>
                      </Row>
                      <Meter
                        testTag={`meter-${v.mount}`}
                        values={[share()]}
                        max={100}
                        hues={[hue()]}
                        labels={['Used']}
                      />
                    </Column>
                  )
                }}
              </For>
            </Section>
          </Show>
        </Column>
      </Scroll>
    </Page>
  )
}

// In the gallery's order. An iii app that keeps only the first eight (an
// older Android parser) keeps these first.
defineApp({
  catalog: 3,
  pages: { root: Root },
  widgets: {
    machine,
    gpu,
    temps,
    traffic,
    volumes,
    health,
    processes,
    workers,
    load,
    host,
    cores,
    power,
    fans,
    pressure,
    battery,
    ssd,
    containers,
  },
})
