/**
 * Stat with `chart="backdrop"` (catalogue 4) in a Home widget: the series
 * runs edge to edge from below the text down to the Stat's bottom edge, and
 * the Stat takes the height its Row gives it. Pick S, M or L above the
 * preview: the same Stats, with more room for their charts. An area, a line
 * and bars; a tap on the widget opens its page.
 */
import { Column, defineApp, defineWidget, Page, Row, Show, Stat, Text, useWidget, Widget } from '@iii-dev/native-ui'

const wave = (base: number, amp: number, phase: number) =>
  Array.from({ length: 30 }, (_, i) => {
    const v = base + amp * Math.sin(i / 3 + phase) + amp * 0.35 * Math.sin(i * 1.7 + phase)
    return Math.round(v * 10) / 10
  })

const CPU = wave(24, 9, 0)
const RAM = wave(58, 3, 1)
const DISK = wave(40, 30, 4).map((v) => Math.max(0, v))
const TEMP = wave(61, 4, 2)

const load = defineWidget({
  title: 'Load',
  icon: 'gauge',
  blurb: 'CPU, memory, disk and temperature',
  sizes: ['S', 'M', 'L'],
  view: () => {
    const w = useWidget<typeof load>()
    return (
      <Widget subtitle="workstation · 15m">
        {/* Each Row takes its share of the height; each Stat's chart, what its text leaves. */}
        <Column gap={8} weight={1}>
          <Row gap={8} weight={1} align="stretch">
            <Stat weight={1} label="CPU" value="24" unit="%" icon="cpu" hue="blue" series={CPU} chart="backdrop" />
            <Show when={w.size() !== 'S'}>
              <Stat
                weight={1}
                label="Memory"
                value="18.4"
                unit="GB"
                icon="memory-stick"
                hue="purple"
                series={RAM}
                seriesKind="line"
                chart="backdrop"
              />
            </Show>
          </Row>
          <Show when={w.size() === 'L'}>
            <Row gap={8} weight={1} align="stretch">
              <Stat
                weight={1}
                label="Disk"
                value="81"
                unit="MB/s"
                icon="hard-drive"
                hue="green"
                series={DISK}
                seriesKind="bar"
                chart="backdrop"
              />
              <Stat
                weight={1}
                label="Temperature"
                value="61"
                unit="°C"
                icon="thermometer"
                hue="amber"
                series={TEMP}
                chart="backdrop"
              />
            </Row>
          </Show>
        </Column>
      </Widget>
    )
  },
})

function Root() {
  return (
    <Page title="Load">
      <Column gap={8} padding={16}>
        <Text>The page a tap on the widget opens.</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root }, widgets: { load } })
