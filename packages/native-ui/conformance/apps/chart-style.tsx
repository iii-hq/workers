/**
 * Catalogue 4, the chart style: Stat.chart (26, enum statChart) and
 * Chart.curve (26, enum curve). Three Stats draw their series as the
 * backdrop (an area, a line and bars) in a Row that stretches them to its
 * height; one draws it under, the default, which does not travel. One
 * Chart joins its points with straight segments; the other is smooth, the
 * default, which does not travel. A press swaps both: the first Stat goes
 * under and the first Chart smooth, the second Chart straight.
 */
import { Button, Chart, Column, createSignal, defineApp, Page, Row, Stat } from '@iii-dev/native-ui'

const CPU = [22, 31, 28, 45, 38, 52, 47, 61, 58, 44]
const RAM = [58, 58, 59, 61, 61, 61, 60, 62, 63, 63]
const IO = [4, 9, 2, 0, 0, 12, 7, 3, 5, 8]

function Root() {
  const [swapped, setSwapped] = createSignal(false)
  return (
    <Page title="Chart style">
      <Column gap={12} padding={16}>
        <Row gap={8} height={120} align="stretch">
          <Stat
            testTag="cpu"
            weight={1}
            label="CPU"
            value="44"
            unit="%"
            icon="cpu"
            hue="blue"
            series={CPU}
            chart={swapped() ? 'under' : 'backdrop'}
          />
          <Stat
            testTag="ram"
            weight={1}
            label="Memory"
            value="63"
            unit="%"
            hue="purple"
            series={RAM}
            seriesKind="line"
            chart="backdrop"
          />
          <Stat
            testTag="io"
            weight={1}
            label="Disk"
            value="8"
            unit="MB/s"
            hue="green"
            series={IO}
            seriesKind="bar"
            chart="backdrop"
          />
        </Row>
        <Stat testTag="under" label="Load" value="2.1" series={[1.8, 2.4, 2.2, 2.1]} />
        <Chart
          testTag="straight"
          kind="line"
          height={120}
          series={[CPU, RAM]}
          curve={swapped() ? 'smooth' : 'straight'}
        />
        <Chart
          testTag="smooth"
          kind="area"
          height={80}
          series={[3, 4, 4, 4, 9, 2, null, 5, 6]}
          hues={['teal']}
          curve={swapped() ? 'straight' : undefined}
        />
        <Button testTag="swap" onPress={() => setSwapped(true)}>
          Swap
        </Button>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 4, pages: { root: Root } })
