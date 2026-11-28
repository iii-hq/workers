/**
 * Gauge is a ring (or a half ring) filled to `value` 0..1. Past its
 * `thresholds` the arc turns warning, then danger; `text` and `label` sit in the middle.
 */
import { Button, Column, createSignal, defineApp, Gauge, Page, Row, Scroll, Text } from '@iii-dev/native-ui'

function Root() {
  const [cpu, setCpu] = createSignal(0.62)
  const step = (d: number) => setCpu(Math.round(Math.min(1, Math.max(0, cpu() + d)) * 100) / 100)
  return (
    <Page title="Gauge">
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Text role="micro" tone="muted">
            thresholds [0.8, 0.95]: press +10% to cross them
          </Text>
          <Row gap={16} align="center">
            <Gauge value={cpu()} thresholds={[0.8, 0.95]} label="CPU" size={96} />
            <Gauge kind="half" value={cpu()} thresholds={[0.8, 0.95]} label="CPU" size={140} />
          </Row>
          <Row gap={8}>
            <Button kind="outline" small onPress={() => step(-0.1)}>
              −10%
            </Button>
            <Button kind="outline" small onPress={() => step(0.1)}>
              +10%
            </Button>
          </Row>
          <Text role="micro" tone="muted">
            hue, text, size
          </Text>
          <Row gap={16} align="center">
            <Gauge value={0.66} text="2/3" label="steps" hue="purple" size={72} />
            <Gauge value={0.4} hue="teal" size={56} />
            <Gauge kind="half" value={0.25} text="25 GB" label="of 100" hue="amber" size={120} />
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
