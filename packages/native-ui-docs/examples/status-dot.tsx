/**
 * StatusDot is a small dot for a live state: a `tone` (ink, ok, warn, alert,
 * accent) or a `hue`, a `size`, and a `pulse` for something running now.
 */
import {
  Card,
  Column,
  createSignal,
  type DotTone,
  defineApp,
  For,
  type Hue,
  Page,
  Row,
  Scroll,
  StatusDot,
  Switch,
  Text,
} from '@iii-dev/native-ui'

const TONES: [DotTone, string][] = [
  ['ink', 'Idle'],
  ['ok', 'Connected'],
  ['warn', 'Waiting for input'],
  ['alert', 'Disconnected'],
  ['accent', 'Running'],
]
const HUES: Hue[] = ['blue', 'purple', 'teal', 'green', 'amber', 'rose']

function Root() {
  const [pulse, setPulse] = createSignal(true)
  return (
    <Page title="StatusDot">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Switch label="pulse" checked={pulse()} onChange={setPulse} />
          <Card gap={10}>
            <For each={TONES}>
              {([tone, label]) => (
                <Row gap={10} align="center">
                  <StatusDot tone={tone} pulse={pulse() && (tone === 'accent' || tone === 'warn')} />
                  <Text weight={1}>{label}</Text>
                  <Text role="idSmall" tone="muted">
                    {tone}
                  </Text>
                </Row>
              )}
            </For>
          </Card>
          <Text role="micro" tone="muted">
            size: 6, 8 (default), 10, 14
          </Text>
          <Row gap={12} align="center">
            <For each={[6, 8, 10, 14]}>{(size) => <StatusDot tone="ok" size={size} />}</For>
          </Row>
          <Text role="micro" tone="muted">
            hue (catalogue 2)
          </Text>
          <Row gap={12} align="center">
            <For each={HUES}>{(hue) => <StatusDot hue={hue} size={10} />}</For>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 2, pages: { root: Root } })
