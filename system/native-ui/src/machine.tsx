/**
 * The Machine widget (catalogue 4, widget.v1) for the iii app's Home: the
 * metrics the person picks, as many as the cell holds. S shows one and M
 * two, as Stats with their history behind the value; L and XL arrange the
 * same figures in the layout picked (a CPU chart with numbers, a grid, one
 * metric highlighted, rings, the percentages overlaid, or a list of
 * sparklines). It reads `system::history` once for the chosen window and
 * then follows `system::on-sample`, rolling the history forward with each
 * sample, while the app is visible. A metric this machine does not report
 * (no GPU, no sensor) is left out once the history says so. A tap opens the
 * System page.
 */
import {
  Chart,
  Column,
  createMemo,
  defineWidget,
  For,
  Gauge,
  param,
  Row,
  Show,
  Stat,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import {
  ago,
  agoLabels,
  celsius,
  clock,
  joined,
  over,
  pct,
  pointTime,
  rate,
  sameList,
  span,
  summary,
  tempLimits,
  WINDOWS,
  type WindowName,
} from './data'
import { useMachine } from './follow'
import { body, type Hue, inRows, Ready, type Tile, Tiles } from './ui'

/** The parameters a metric's series depend on. */
interface Ctx {
  volume: string
  gpu: string
}

interface Metric {
  label: string
  icon: string
  hue: Hue
  /** The series it reads (summed when several). */
  keys: (c: Ctx) => string[]
  /** A reading as `[value, unit]`. */
  show: (n: number | null) => [string, string]
  /** A share of 100 (the overlay draws these). */
  percent?: boolean
  /** Its ring's thresholds, as fractions; no ring for a rate or the load. */
  ring?: number[]
}

const percent = (n: number | null): [string, string] => [pct(n), '%']
const perSecond = (n: number | null): [string, string] => (n === null ? ['–', 'B/s'] : rate(n))

/** The CPU line, as on the System page. */
export const CPU_LINE = 85

export const METRICS: Record<string, Metric> = {
  cpu: { label: 'CPU', icon: 'cpu', hue: 'blue', keys: () => ['cpu'], show: percent, percent: true, ring: [0.85] },
  ram: {
    label: 'Memory',
    icon: 'memory-stick',
    hue: 'purple',
    keys: () => ['ram'],
    show: percent,
    percent: true,
    ring: [0.75, 0.9],
  },
  temp: { label: 'Temperature', icon: 'thermometer', hue: 'amber', keys: () => ['temp'], show: celsius, ring: [] },
  gpu: {
    label: 'GPU',
    icon: 'gpu',
    hue: 'teal',
    keys: (c) => [c.gpu ? `gpu:${c.gpu}` : 'gpu'],
    show: percent,
    percent: true,
    ring: [0.9],
  },
  vram: {
    label: 'GPU memory',
    icon: 'microchip',
    hue: 'teal',
    keys: (c) => [c.gpu ? `vram:${c.gpu}` : 'vram'],
    show: percent,
    percent: true,
    ring: [0.75, 0.9],
  },
  disk: { label: 'Disk', icon: 'hard-drive', hue: 'green', keys: () => ['disk.read', 'disk.write'], show: perSecond },
  net: { label: 'Network', icon: 'network', hue: 'blue', keys: () => ['net.rx', 'net.tx'], show: perSecond },
  space: {
    label: 'Space',
    icon: 'database',
    hue: 'rose',
    keys: (c) => [c.volume ? `space:${c.volume}` : 'space'],
    show: percent,
    percent: true,
    ring: [0.75, 0.9],
  },
  load: {
    label: 'Load',
    icon: 'activity',
    hue: 'purple',
    keys: () => ['load'],
    show: (n) => [n === null ? '–' : n.toFixed(2), ''],
  },
  swap: {
    label: 'Swap',
    icon: 'layers',
    hue: 'purple',
    keys: () => ['swap'],
    show: percent,
    percent: true,
    ring: [0.75, 0.9],
  },
}

const LAYOUTS = [
  { value: 'auto', label: 'Automatic' },
  { value: 'chart', label: 'Chart and numbers' },
  { value: 'grid', label: 'Grid' },
  { value: 'highlight', label: 'Highlight' },
  { value: 'gauges', label: 'Gauges' },
  { value: 'overlay', label: 'Overlay' },
  { value: 'list', label: 'List' },
]

const HUES: Hue[] = ['blue', 'purple', 'teal', 'green', 'amber', 'rose']

export const machine = defineWidget({
  title: 'Machine',
  icon: 'cpu',
  blurb: 'CPU, memory, temperature, GPU, disk and network of the machine the engine runs on',
  sizes: ['S', 'M', 'L', 'XL'],
  params: {
    metrics: param.many(
      Object.entries(METRICS).map(([value, m]) => ({ value, label: m.label, icon: m.icon })),
      {
        label: 'Metrics',
        default: ['cpu', 'ram', 'temp', 'gpu', 'net', 'disk'],
        min: 1,
        max: { S: 1, M: 2, L: 6, XL: 8 },
      },
    ),
    window: param.one(
      WINDOWS.map((w) => ({ value: w.name, label: w.label })),
      { label: 'History', default: '15m' },
    ),
    volume: param.from('system::volumes', { label: 'Volume', when: { metrics: 'space' } }),
    gpu: param.from('system::gpus', { label: 'GPU', when: { metrics: 'gpu' } }),
    chart: param.one(
      [
        { value: 'backdrop', label: 'Behind' },
        { value: 'under', label: 'Under' },
        { value: 'none', label: 'None' },
      ],
      { label: 'Chart', default: 'backdrop' },
    ),
    layout: param.one(LAYOUTS, { label: 'Layout', default: 'auto', sizes: ['L', 'XL'] }),
  },
  view: MachineView,
})

function MachineView() {
  const w = useWidget<typeof machine>()
  const ctx = (): Ctx => ({ volume: w.params().volume, gpu: w.params().gpu })
  const chosen = createMemo(() => w.params().metrics.filter((k) => METRICS[k]), [], sameList)
  const big = () => w.size() === 'L' || w.size() === 'XL'
  const xl = () => w.size() === 'XL'
  const layout = createMemo(() => {
    if (!big()) return 'small'
    const l = w.params().layout
    return l === 'auto' || !LAYOUTS.some((x) => x.value === l) ? (xl() ? 'chart' : 'grid') : l
  })
  const mode = () => w.params().chart
  const charted = () => mode() !== 'none'
  const statChart = () => (mode() === 'under' ? 'under' : 'backdrop')

  const feed = useMachine({
    // The chosen metrics' series and the chart's, whatever the size: a
    // new size reads nothing again.
    series: () => {
      const out = new Set(['cpu', ...METRICS.gpu.keys(ctx())])
      for (const k of chosen()) for (const s of METRICS[k].keys(ctx())) out.add(s)
      return [...out]
    },
    window: () => w.params().window as WindowName,
    // The temperature's ring needs its sensor's limit.
    snapshot: () => layout() === 'gauges' && chosen().includes('temp'),
  })

  const reading = (k: string): number | null => {
    let total: number | null = null
    for (const key of METRICS[k].keys(ctx())) {
      const v = feed.now(key)
      if (v !== null) total = (total ?? 0) + v
    }
    return total
  }
  const points = (k: string) => feed.points(...METRICS[k].keys(ctx()))
  const label = (k: string) =>
    k === 'space' && w.params().volume && w.params().volume !== '/' ? w.params().volume : METRICS[k].label
  const text = (k: string, n: number | null) => joined(METRICS[k].show(n))

  // The chosen metrics this machine reports, as many as the size shows.
  const shown = createMemo(
    () => {
      const all = chosen()
      const here = all.filter((k) => METRICS[k].keys(ctx()).some((key) => feed.reports(key)))
      return (here.length ? here : all).slice(0, w.max('metrics'))
    },
    [],
    sameList,
  )
  const hasGpu = () => METRICS.gpu.keys(ctx()).some((key) => key in (feed.history()?.series ?? {}))
  const windowLabel = () => WINDOWS.find((x) => x.name === w.params().window)?.label ?? w.params().window
  const hot = () => (reading('cpu') ?? 0) >= CPU_LINE

  /** Average, peak and its time over the window (`long`), or the peak alone; for the CPU, the time over 85 %. */
  const insight = (k: string, long: boolean): string | undefined => {
    const h = feed.history()
    const p = points(k)
    const s = summary(p)
    if (!h || s.peak === null) return undefined
    const peak = `peak ${text(k, s.peak)} at ${clock(pointTime(h, s.at, p.length))}`
    const hot = k === 'cpu' ? over(p, CPU_LINE) * h.step_s : 0
    if (!long) return hot ? `${span(hot)} over ${CPU_LINE}%` : peak
    return `avg ${text(k, s.avg)} · ${peak}${hot ? ` · ${span(hot)} over ${CPU_LINE}%` : ''}`
  }

  const tile = (k: string, o: { series: boolean; icon?: boolean; detail?: boolean }): Tile => ({
    key: k,
    label: label(k),
    value: METRICS[k].show(reading(k)),
    hue: METRICS[k].hue,
    icon: o.icon === false ? undefined : METRICS[k].icon,
    detail: o.detail ? insight(k, false) : undefined,
    series: o.series && charted() ? points(k) : null,
  })

  /** A number with no chart, for the rows beside or under a chart. */
  const plain = (k: string) => (
    <Stat
      testTag={`machine-${k}`}
      weight={1}
      label={label(k)}
      value={METRICS[k].show(reading(k))[0]}
      unit={METRICS[k].show(reading(k))[1]}
      hue={METRICS[k].hue}
    />
  )

  /** A number with its history behind it, where a column gives it the height. */
  const backed = (k: string) => (
    <Stat
      testTag={`machine-${k}`}
      weight={1}
      label={label(k)}
      value={METRICS[k].show(reading(k))[0]}
      unit={METRICS[k].show(reading(k))[1]}
      hue={METRICS[k].hue}
      series={charted() ? points(k) : null}
      chart={statChart()}
    />
  )

  const n = () => points('cpu').length
  const labels = () => {
    const h = feed.history()
    return h ? agoLabels(h, n()) : []
  }

  /** The CPU (and GPU) chart of the Chart layout. */
  const cpuChart = () => (
    <Chart
      testTag="machine-chart"
      weight={1}
      kind="area"
      series={hasGpu() ? [points('cpu'), points('gpu')] : points('cpu')}
      hues={hasGpu() ? ['blue', 'teal'] : ['blue']}
      legend={
        hasGpu()
          ? [`CPU ${text('cpu', reading('cpu'))}`, `GPU ${text('gpu', reading('gpu'))}`]
          : [`CPU ${text('cpu', reading('cpu'))}`]
      }
      thresholds={[{ value: CPU_LINE, tone: 'warning', label: `${CPU_LINE}%` }]}
      min={0}
      max={100}
      unit="%"
      axes={xl()}
      labels={xl() ? labels() : undefined}
      height={-1}
    />
  )
  const others = createMemo(() => shown().filter((k) => k !== 'cpu' && k !== 'gpu'), [], sameList)

  const ringed = createMemo(
    () =>
      shown()
        .filter((k) => METRICS[k].ring)
        .slice(0, xl() ? 6 : 4),
    [],
    sameList,
  )
  const ring = (k: string) => {
    const v = reading(k)
    if (k !== 'temp') return { value: (v ?? 0) / 100, text: undefined, thresholds: METRICS[k].ring as number[] }
    const s = feed.snapshot()
    const sensor = s?.temps.find((t) => t.id === 'cpu') ?? s?.temps[0]
    const lim = tempLimits(sensor?.max)
    return {
      value: (v ?? 0) / lim.top,
      text: joined(celsius(v)),
      thresholds: [lim.warn / lim.top, lim.danger / lim.top],
    }
  }
  // L two per row; XL all four in a row, more in two rows.
  const ringCols = () =>
    xl() ? Math.max(1, ringed().length <= 4 ? ringed().length : Math.ceil(ringed().length / 2)) : 2
  const ringSize = () => {
    const cols = ringCols()
    const rows = Math.max(1, Math.ceil(ringed().length / cols))
    const b = body(w.box(), w.size())
    const fit = Math.min((b.w - 8 * (cols - 1)) / cols, (b.h - 8 * (rows - 1)) / rows)
    return Math.max(56, Math.min(160, Math.floor(fit)))
  }

  // Up to four percentages, each in its own hue.
  const overlaid = createMemo(
    () =>
      shown()
        .filter((k) => METRICS[k].percent)
        .slice(0, 4),
    [],
    sameList,
  )
  const overlayHues = () => {
    const used = new Set<Hue>()
    return overlaid().map((k) => {
      const h = used.has(METRICS[k].hue) ? (HUES.find((x) => !used.has(x)) ?? 'blue') : METRICS[k].hue
      used.add(h)
      return h
    })
  }
  const overlaySeries = () => {
    const all = overlaid().map(points)
    const len = Math.max(0, ...all.map((p) => p.length))
    return all.map((p) => (p.length === len ? p : [...Array<null>(len - p.length).fill(null), ...p]))
  }

  const listed = () => shown().slice(0, xl() ? 8 : 6)

  return (
    <Widget
      subtitle={big() ? `Last ${windowLabel()}` : undefined}
      tone={hot() ? 'attention' : 'default'}
      open="root"
      testTag="machine"
    >
      <Ready tag="machine" ready={feed.any()} error={feed.error()}>
        <Show when={layout() === 'small' || layout() === 'grid'}>
          <Column gap={8} weight={1} testTag="machine-stats">
            <Tiles
              tag="machine"
              keys={shown().slice(0, layout() === 'grid' ? (xl() ? 6 : 4) : w.max('metrics'))}
              tile={(k) => tile(k, { series: true, detail: big() })}
              per={xl() ? 3 : 2}
              chart={statChart()}
            />
          </Column>
        </Show>

        <Show when={layout() === 'chart'}>
          <Show
            when={xl()}
            fallback={
              <Column gap={8} weight={1} testTag="machine-chart-layout">
                {cpuChart()}
                <Row gap={8} visible={others().length > 0} testTag="machine-numbers">
                  <For each={others().slice(0, 2)}>{plain}</For>
                </Row>
              </Column>
            }
          >
            <Row gap={12} weight={1} align="stretch" testTag="machine-chart-layout">
              {cpuChart()}
              <Column gap={8} width={260} visible={others().length > 0} testTag="machine-numbers">
                <For each={inRows(others().slice(0, 6), 2)}>
                  {(row) => (
                    <Row gap={8} weight={1} align="stretch">
                      <For each={row}>{backed}</For>
                    </Row>
                  )}
                </For>
              </Column>
            </Row>
          </Show>
        </Show>

        <Show when={layout() === 'highlight' && shown()[0]}>
          {(first) => (
            <Column gap={8} weight={1} testTag="machine-highlight">
              <Stat
                testTag={`machine-${first()}`}
                weight={1}
                label={label(first())}
                value={METRICS[first()].show(reading(first()))[0]}
                unit={METRICS[first()].show(reading(first()))[1]}
                icon={METRICS[first()].icon}
                hue={METRICS[first()].hue}
                detail={insight(first(), true)}
                series={charted() ? points(first()) : null}
                chart={statChart()}
              />
              <Row gap={8} visible={xl() && charted() && n() > 1} testTag="machine-axis">
                <Text role="micro" tone="muted" weight={1}>
                  {ago((n() - 1) * (feed.history()?.step_s ?? 0))}
                </Text>
                <Text role="micro" tone="muted">
                  now
                </Text>
              </Row>
              <Row gap={8} visible={shown().length > 1} testTag="machine-others">
                <For each={shown().slice(1, xl() ? 6 : 4)}>{plain}</For>
              </Row>
            </Column>
          )}
        </Show>

        <Show when={layout() === 'gauges'}>
          <Show
            when={ringed().length > 0}
            fallback={
              <Text testTag="machine-gauges-none" tone="muted" role="small" maxLines={3}>
                Rings show what has a ceiling: CPU, memory, swap, GPU, GPU memory, space or temperature. Disk, network
                and load are rates.
              </Text>
            }
          >
            <Column gap={8} weight={1} justify="spaceAround" testTag="machine-gauges">
              <For each={inRows(ringed(), ringCols())}>
                {(row) => (
                  <Row gap={8} justify="spaceAround">
                    <For each={row}>
                      {(k) => (
                        <Gauge
                          testTag={`machine-gauge-${k}`}
                          value={ring(k).value}
                          text={ring(k).text}
                          label={label(k)}
                          thresholds={ring(k).thresholds}
                          hue={METRICS[k].hue}
                          size={ringSize()}
                        />
                      )}
                    </For>
                  </Row>
                )}
              </For>
            </Column>
          </Show>
        </Show>

        <Show when={layout() === 'overlay'}>
          <Show
            when={overlaid().length > 0}
            fallback={
              <Text testTag="machine-overlay-none" tone="muted" role="small" maxLines={3}>
                The overlay draws percentages: pick CPU, memory, swap, GPU, GPU memory or space.
              </Text>
            }
          >
            <Row gap={12} weight={1} align="stretch" testTag="machine-overlay-layout">
              <Chart
                testTag="machine-overlay"
                weight={1}
                kind="area"
                series={overlaySeries()}
                hues={overlayHues()}
                legend={overlaid().map((k) => `${label(k)} ${text(k, reading(k))}`)}
                min={0}
                max={100}
                unit="%"
                axes={xl()}
                labels={xl() ? labels() : undefined}
                height={-1}
              />
              <Column gap={8} width={260} visible={xl()} testTag="machine-overlay-table">
                <For each={inRows(overlaid(), 2)}>
                  {(row) => (
                    <Row gap={8} weight={1} align="stretch">
                      <For each={row}>
                        {(k) => (
                          <Stat
                            testTag={`machine-overlay-${k}`}
                            weight={1}
                            label={label(k)}
                            value={METRICS[k].show(reading(k))[0]}
                            unit={METRICS[k].show(reading(k))[1]}
                            hue={overlayHues()[overlaid().indexOf(k)]}
                            detail={`peak ${text(k, summary(points(k)).peak)}`}
                          />
                        )}
                      </For>
                    </Row>
                  )}
                </For>
              </Column>
            </Row>
          </Show>
        </Show>

        <Show when={layout() === 'list'}>
          <Column gap={6} weight={1} testTag="machine-list">
            <Row gap={10} visible={xl()}>
              <Text role="micro" tone="muted" width={110}>
                METRIC
              </Text>
              <Text role="micro" tone="muted" weight={1}>
                {`LAST ${windowLabel().toUpperCase()}`}
              </Text>
              <Text role="micro" tone="muted" width={76} align="end">
                NOW
              </Text>
              <Text role="micro" tone="muted" width={64} align="end">
                AVG
              </Text>
              <Text role="micro" tone="muted" width={64} align="end">
                PEAK
              </Text>
            </Row>
            <For each={listed()}>
              {(k) => (
                <Row gap={10} weight={1} align="center" testTag={`machine-row-${k}`}>
                  <Text role="small" width={110} weight={charted() ? 0 : 1} maxLines={1}>
                    {label(k)}
                  </Text>
                  <Chart
                    testTag={`machine-spark-${k}`}
                    visible={charted()}
                    weight={1}
                    height={-1}
                    kind="area"
                    series={points(k)}
                    hues={[METRICS[k].hue]}
                  />
                  <Text testTag={`machine-value-${k}`} role="strong" width={76} align="end" maxLines={1}>
                    {text(k, reading(k))}
                  </Text>
                  <Text role="small" tone="secondary" width={64} align="end" visible={xl()} maxLines={1}>
                    {text(k, summary(points(k)).avg)}
                  </Text>
                  <Text role="small" tone="secondary" width={64} align="end" visible={xl()} maxLines={1}>
                    {text(k, summary(points(k)).peak)}
                  </Text>
                </Row>
              )}
            </For>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}
