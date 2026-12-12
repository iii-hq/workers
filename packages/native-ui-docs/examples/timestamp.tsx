/**
 * Timestamp formats a moment (`at`, epoch ms) in the person's locale, and the
 * host keeps it current on its own: "5 min ago" ticks over, `elapsed` runs like a timer.
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  For,
  Page,
  Row,
  Scroll,
  Text,
  type TimeStyle,
  Timestamp,
} from '@iii-dev/native-ui'

const MIN = 60_000
const HOUR = 60 * MIN
const DAY = 24 * HOUR

function Root() {
  const now = Date.now()
  const [started, setStarted] = createSignal(now - 65_000)
  const rows: [string, number, TimeStyle][] = [
    ['relative, 5 min ago', now - 5 * MIN, 'relative'],
    ['relative, 3 days ago', now - 3 * DAY, 'relative'],
    ['relative, in 2 hours', now + 2 * HOUR, 'relative'],
    ['short, 3 hours ago', now - 3 * HOUR, 'short'],
    ['date', now - 40 * DAY, 'date'],
    ['time', now - 2 * HOUR, 'time'],
    ['dateTime', now - 40 * DAY, 'dateTime'],
  ]
  return (
    <Page title="Timestamp">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card gap={8}>
            <For each={rows}>
              {([label, at, style]) => (
                <Row gap={8} align="center">
                  <Text weight={1} tone="secondary">
                    {label}
                  </Text>
                  <Timestamp at={at} style={style} role="code" />
                </Row>
              )}
            </For>
          </Card>
          <Text role="micro" tone="muted">
            elapsed: a running timer
          </Text>
          <Card>
            <Row gap={8} align="center">
              <Text weight={1}>Agent running for</Text>
              <Timestamp at={started()} style="elapsed" role="heading" tone="accent" />
            </Row>
          </Card>
          <Button kind="outline" icon="rotate-ccw" onPress={() => setStarted(Date.now())}>
            Restart the timer
          </Button>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
