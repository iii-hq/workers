/**
 * The Machine widget (catalogue 4, widget.v1) for the iii app's Home: the
 * metrics the person picks, as many as the cell holds (S one, M two, L four
 * with sparklines, XL six beside a CPU and GPU chart). It reads
 * `system::history` once for the chosen window and then follows
 * `system::on-sample`, rolling the history forward with each sample, while
 * the app is visible. A metric this machine does not report (no GPU, no
 * sensor) is left out once the history says so. A tap opens the System
 * page.
 */
import {
  Chart,
  Column,
  createEffect,
  createMemo,
  createSignal,
  defineWidget,
  For,
  type Hue,
  iii,
  onCleanup,
  param,
  Row,
  Show,
  Stat,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { type History, latest, pct, rate, roll, type Sample, sum, WINDOWS, type WindowName } from './data'

type Points = (number | null)[]

interface Metric {
  label: string
  icon: string
  hue: Hue
  /** The series it reads (summed when several); `volume` is the Volume parameter. */
  keys: (volume: string) => string[]
  /** A reading as `[value, unit]`. */
  show: (n: number | null) => [string, string]
}

const percent = (n: number | null): [string, string] => [pct(n), '%']
const perSecond = (n: number | null): [string, string] => (n === null ? ['–', 'B/s'] : rate(n))

/** The CPU line on the XL chart, as on the System page. */
export const CPU_LINE = 85

export const METRICS: Record<string, Metric> = {
  cpu: { label: 'CPU', icon: 'cpu', hue: 'blue', keys: () => ['cpu'], show: percent },
  ram: { label: 'Memory', icon: 'memory-stick', hue: 'purple', keys: () => ['ram'], show: percent },
  temp: { label: 'Temperature', icon: 'thermometer', hue: 'amber', keys: () => ['temp'], show: (n) => [pct(n), '°C'] },
  gpu: { label: 'GPU', icon: 'gpu', hue: 'teal', keys: () => ['gpu'], show: percent },
  vram: { label: 'GPU memory', icon: 'microchip', hue: 'teal', keys: () => ['vram'], show: percent },
  disk: { label: 'Disk', icon: 'hard-drive', hue: 'green', keys: () => ['disk.read', 'disk.write'], show: perSecond },
  net: { label: 'Network', icon: 'network', hue: 'blue', keys: () => ['net.rx', 'net.tx'], show: perSecond },
  space: {
    label: 'Space',
    icon: 'database',
    hue: 'rose',
    keys: (volume) => [volume ? `space:${volume}` : 'space'],
    show: percent,
  },
  load: {
    label: 'Load',
    icon: 'activity',
    hue: 'purple',
    keys: () => ['load'],
    show: (n) => [n === null ? '–' : n.toFixed(2), ''],
  },
  swap: { label: 'Swap', icon: 'layers', hue: 'purple', keys: () => ['swap'], show: percent },
}

/** Two to a row. */
function pairs<T>(items: T[]): T[][] {
  const out: T[][] = []
  for (let i = 0; i < items.length; i += 2) out.push(items.slice(i, i + 2))
  return out
}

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
        max: { S: 1, M: 2, L: 4, XL: 6 },
      },
    ),
    window: param.one(
      WINDOWS.map((w) => ({ value: w.name, label: w.label })),
      { label: 'History', default: '15m' },
    ),
    volume: param.from('system::volumes', { label: 'Volume', when: { metrics: 'space' } }),
  },
  view: MachineView,
})

function MachineView() {
  const w = useWidget<typeof machine>()
  const [history, setHistory] = createSignal<History | null>(null)
  const [values, setValues] = createSignal<Record<string, number>>({})
  const [following, setFollowing] = createSignal(false)
  const [error, setError] = createSignal('')
  // Samples averaged into the newest point so far.
  let open = 1
  // Bumped on each read, so an older answer never overwrites a newer one.
  let generation = 0

  const volume = () => w.params().volume
  const chosen = createMemo(() => w.params().metrics.filter((k) => METRICS[k]))
  // What to read: the chosen metrics' series and the XL chart's, as one
  // string so the read happens again only when it changes.
  const keys = createMemo(() => {
    const out = new Set(['cpu', 'gpu'])
    for (const k of chosen()) for (const s of METRICS[k].keys(volume())) out.add(s)
    return [...out].join(',')
  })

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

  // Follow while the app is visible; read once the observer is active, so
  // no sample falls between the read and the first event.
  createEffect(() => {
    if (!iii.env.visible) return
    let live = true
    const sub = iii.on<Sample>('system::on-sample', {}, onSample)
    onCleanup(() => {
      live = false
      sub()
      setFollowing(false)
    })
    void sub.ready.then(
      () => live && setFollowing(true),
      (e: Error) => live && setError(`Couldn't follow the machine: ${e.message ?? e}`),
    )
  })

  createEffect(() => {
    if (!following()) return
    const series = keys().split(',')
    const window = w.params().window as WindowName
    const mine = ++generation
    iii.call<History>('system::history', { series, window }, { timeoutMs: 10_000 }).then(
      (h) => {
        if (mine !== generation) return
        open = 1
        setHistory(h)
        setError('')
      },
      (e: Error) => mine === generation && setError(`Couldn't read the history: ${e.message ?? e}`),
    )
  })

  const reading = (m: Metric): number | null => {
    let total: number | null = null
    for (const k of m.keys(volume())) {
      const v = values()[k] ?? latest(history()?.series[k])
      if (typeof v === 'number') total = (total ?? 0) + v
    }
    return total
  }
  const points = (m: Metric): Points => {
    const h = history()
    if (!h) return []
    return m.keys(volume()).reduce<Points>((acc, k) => sum(acc, h.series[k] ?? []), [])
  }
  const reported = (m: Metric) => {
    const h = history()
    return !h || m.keys(volume()).some((k) => k in h.series)
  }
  const label = (key: string) => (key === 'space' && volume() && volume() !== '/' ? volume() : METRICS[key].label)

  // The chosen metrics this machine reports, as many as the size shows.
  const shown = createMemo(() => {
    const all = chosen()
    const here = all.filter((k) => reported(METRICS[k]))
    return (here.length ? here : all).slice(0, w.max('metrics'))
  })
  const rows = createMemo(() => pairs(shown()))
  const hasGpu = () => {
    const h = history()
    return h !== null && 'gpu' in h.series
  }
  const windowLabel = () => WINDOWS.find((x) => x.name === w.params().window)?.label ?? w.params().window
  const big = () => w.size() === 'L' || w.size() === 'XL'
  const hot = () => (reading(METRICS.cpu) ?? 0) >= CPU_LINE

  const tile = (key: string, opts: { icon: boolean; series: () => boolean }) => {
    const m = METRICS[key]
    const shownValue = () => m.show(reading(m))
    return (
      <Stat
        testTag={`machine-${key}`}
        weight={1}
        label={label(key)}
        value={shownValue()[0]}
        unit={shownValue()[1]}
        icon={opts.icon ? m.icon : undefined}
        hue={m.hue}
        series={opts.series() ? points(m) : null}
      />
    )
  }

  return (
    <Widget
      subtitle={big() ? `Last ${windowLabel()}` : undefined}
      tone={hot() ? 'attention' : 'default'}
      open="root"
      testTag="machine"
    >
      <Show when={!(error() && Object.keys(values()).length === 0)} fallback={<ErrorText text={error()} />}>
        <Show
          when={w.size() === 'XL'}
          fallback={
            <Column gap={8} testTag="machine-stats">
              <For each={rows()}>
                {(row) => (
                  <Row gap={8}>
                    <For each={row}>{(key) => tile(key, { icon: true, series: () => w.size() === 'L' })}</For>
                  </Row>
                )}
              </For>
            </Column>
          }
        >
          <Row gap={12} weight={1} align="stretch" testTag="machine-xl">
            <Chart
              testTag="machine-chart"
              weight={1}
              kind="area"
              series={hasGpu() ? [points(METRICS.cpu), points(METRICS.gpu)] : points(METRICS.cpu)}
              hues={hasGpu() ? ['blue', 'teal'] : ['blue']}
              legend={hasGpu() ? ['CPU', 'GPU'] : ['CPU']}
              thresholds={[{ value: CPU_LINE, tone: 'warning', label: `${CPU_LINE}%` }]}
              min={0}
              max={100}
              unit="%"
              height={-1}
            />
            <Column gap={8} width={260} testTag="machine-xl-stats">
              <For each={rows()}>
                {(row) => (
                  <Row gap={8}>
                    <For each={row}>{(key) => tile(key, { icon: false, series: () => false })}</For>
                  </Row>
                )}
              </For>
            </Column>
          </Row>
        </Show>
      </Show>
    </Widget>
  )
}

function ErrorText(props: { text: string }) {
  return (
    <Text testTag="machine-error" tone="danger" role="small" maxLines={3}>
      {props.text}
    </Text>
  )
}
