/**
 * Stat is a figure with its label, formatted by the script: a `unit`, a
 * `delta` with its tone, a `detail` line and a sparkline of `series`.
 */
import { Column, createSignal, defineApp, Page, Row, Scroll, Stat, Text } from '@iii-dev/native-ui'

const LATENCY = [212, 198, 230, 205, 190, 184, 176, 188, 181, 172, 169, 182]
const ERRORS = [2, 3, 1, 4, 8, 6, 3, 2, 5, 1]

function Root() {
  const [picked, setPicked] = createSignal('Scrub a sparkline')
  const [opened, setOpened] = createSignal(0)
  return (
    <Page title="Stat">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Row gap={12}>
            <Stat
              weight={1}
              label="p95 latency"
              value="182"
              unit="ms"
              icon="timer"
              hue="blue"
              delta="-12%"
              deltaTone="success"
              series={LATENCY}
              onSelect={(i) => setPicked(`latency, point ${i}: ${LATENCY[i]} ms`)}
            />
            <Stat
              weight={1}
              label="Errors"
              value="27"
              icon="triangle-alert"
              hue="rose"
              delta="+9"
              deltaTone="danger"
              series={ERRORS}
              seriesKind="bar"
              onSelect={(i) => setPicked(`errors, point ${i}: ${ERRORS[i]}`)}
            />
          </Row>
          <Row gap={12}>
            <Stat weight={1} label="Workers" value="14" detail="2 updated today" icon="boxes" />
            <Stat
              weight={1}
              label="Throughput"
              value="1.2k"
              unit="req/s"
              hue="teal"
              series={[800, 950, 1020, 980, 1100, 1240, 1190]}
              seriesKind="area"
              onPress={() => setOpened(opened() + 1)}
            />
          </Row>
          <Text role="small" tone="muted">
            {picked()}
          </Text>
          <Text role="small" tone="muted">{`Throughput tile opened ${opened()} times (onPress)`}</Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
