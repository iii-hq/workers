/**
 * A Home widget (catalogue 4): Machine draws a host's load at each size, S
 * to XL, with a per-size limit on its metrics (sparklines only at L, where
 * they fit). Pick a size above the
 * preview; a tap opens the app's root page, and Back comes back.
 */
import {
  Chart,
  Column,
  defineApp,
  defineWidget,
  For,
  Page,
  param,
  Row,
  Show,
  Stat,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'

const wave = (base: number, amp: number, phase: number) =>
  Array.from({ length: 30 }, (_, i) => Math.round(base + amp * Math.sin(i / 3 + phase)))

const METRICS = {
  cpu: { label: 'CPU', value: '24', unit: '%', icon: 'cpu', hue: 'blue', series: wave(24, 9, 0) },
  ram: { label: 'Memory', value: '18.4', unit: 'GB', icon: 'memory-stick', hue: 'purple', series: wave(58, 3, 1) },
  temp: { label: 'Temperature', value: '61', unit: '°C', icon: 'thermometer', hue: 'amber', series: wave(61, 4, 2) },
  gpu: { label: 'GPU', value: '7', unit: '%', icon: 'gpu', hue: 'teal', series: wave(7, 5, 3) },
} as const

type Key = keyof typeof METRICS

const machine = defineWidget({
  title: 'Machine',
  icon: 'cpu',
  blurb: 'CPU, memory, temperature and GPU',
  sizes: ['S', 'M', 'L', 'XL'],
  params: {
    metrics: param.many(
      (Object.keys(METRICS) as Key[]).map((value) => ({
        value,
        label: METRICS[value].label,
        icon: METRICS[value].icon,
      })),
      { label: 'Metrics', default: ['cpu', 'ram', 'temp', 'gpu'], min: 1, max: { S: 1, M: 2, L: 4, XL: 4 } },
    ),
    window: param.one(['1m', '15m', '1h'], { label: 'History', default: '15m' }),
  },
  view: () => {
    const w = useWidget<typeof machine>()
    const shown = () =>
      w
        .params()
        .metrics.slice(0, w.max('metrics'))
        .map((k) => METRICS[k as Key])
    // Two to a row; sparklines only where they fit (L).
    const rows = () => [shown().slice(0, 2), shown().slice(2)].filter((row) => row.length)
    return (
      <Widget subtitle={`workstation · ${w.params().window}`} badge="24%">
        <Show
          when={w.size() === 'XL'}
          fallback={
            <Column gap={8}>
              <For each={rows()}>
                {(row) => (
                  <Row gap={8}>
                    <For each={row}>
                      {(m) => (
                        <Stat
                          weight={1}
                          label={m.label}
                          value={m.value}
                          unit={m.unit}
                          icon={m.icon}
                          hue={m.hue}
                          series={w.size() === 'L' ? [...m.series] : null}
                        />
                      )}
                    </For>
                  </Row>
                )}
              </For>
            </Column>
          }
        >
          <Row gap={12} weight={1} align="stretch">
            <Chart
              weight={1}
              kind="area"
              series={[[...METRICS.cpu.series], [...METRICS.gpu.series]]}
              legend={['CPU', 'GPU']}
              min={0}
              max={100}
              unit="%"
              height={-1}
            />
            <Column gap={8} width={260}>
              <For each={rows()}>
                {(row) => (
                  <Row gap={8}>
                    <For each={row}>
                      {(m) => <Stat weight={1} label={m.label} value={m.value} unit={m.unit} hue={m.hue} />}
                    </For>
                  </Row>
                )}
              </For>
            </Column>
          </Row>
        </Show>
      </Widget>
    )
  },
})

function Root() {
  return (
    <Page title="Machine">
      <Column gap={8} padding={16}>
        <Text>The page a tap on the widget opens.</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root }, widgets: { machine } })
