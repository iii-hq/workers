/**
 * Countdown counts down to `until` (epoch ms) on the host's clock: the script
 * sends the moment once, never a text a second. `onEnd` comes once, at zero.
 */
import { Column, Countdown, createSignal, defineApp, Page, Row, Scroll, Text } from '@iii-dev/native-ui'

const MIN = 60_000

function Root() {
  const now = Date.now()
  const [next, setNext] = createSignal(now + 3 * MIN + 12_000)
  const [runs, setRuns] = createSignal(0)
  return (
    <Page title="Countdown">
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Row gap={20} align="center">
            <Countdown kind="ring" from={now - 11 * MIN} until={next()} hue="blue" size={140} />
            <Column gap={4}>
              <Countdown until={next()} size={40} />
              <Countdown kind="text" until={next()} tone="muted" />
            </Column>
          </Row>
          <Countdown kind="bar" from={now - 6 * MIN} until={now + 4 * MIN} hue="teal" />
          <Text role="micro" tone="muted">{`Ends in 5 seconds, then again (${runs()} so far)`}</Text>
          <Countdown
            until={now + 5000 + runs() * 5000}
            role="heading"
            onEnd={() => {
              setRuns((n) => n + 1)
              setNext(Date.now() + 3 * MIN)
            }}
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
