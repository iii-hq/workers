/**
 * `ahead` has a bar Chart's points still to come: hollow bars after a line at
 * now, on the same scale. `onSelect` counts them after those of `series`; with
 * `live`, one turns solid by itself when its time comes.
 */
import { Card, Chart, Column, createSignal, defineApp, onCleanup, Page, Scroll, Text } from '@iii-dev/native-ui'

const SENT = [3, 5, 4, 8, 12, 9, 7, 10]
const PLANNED = [8, 6, 4, 2]
const LABELS = Array.from({ length: SENT.length + PLANNED.length }, (_, i) => `${8 + i}h`)

const talk = (n: number, seed: number) =>
  Array.from({ length: n }, (_, i) => Math.round(Math.abs(Math.sin(i * seed)) * 100) / 100)
/** A speech of 40 stretches of 200 ms: some were heard, the rest is still to be said. */
const SPEECH = talk(40, 0.37)

function Root() {
  const [picked, setPicked] = createSignal<number | null>(null)
  const [said, setSaid] = createSignal({ n: 12, at: Date.now() })
  // The host moves the line by itself; the script only says, now and then, what is behind it.
  const timer = setInterval(() => setSaid(({ n }) => ({ n: n + 10 > 40 ? 12 : n + 10, at: Date.now() })), 2000)
  onCleanup(() => clearInterval(timer))
  const detail = () => {
    const i = picked()
    if (i === null) return 'Tap a bar.'
    return i < SENT.length ? `${SENT[i]} sent at ${LABELS[i]}` : `${PLANNED[i - SENT.length]} planned at ${LABELS[i]}`
  }
  return (
    <Page title="Chart">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card gap={8}>
            <Text role="micro" tone="muted">
              Emails, and those scheduled
            </Text>
            <Chart
              kind="bar"
              series={SENT}
              ahead={PLANNED}
              labels={LABELS}
              axes
              height={180}
              selected={picked()}
              onSelect={setPicked}
            />
            <Text role="small">{detail()}</Text>
          </Card>
          <Card gap={8}>
            <Text role="micro" tone="muted">
              A voice, said and still to say
            </Text>
            <Chart
              kind="bar"
              series={SPEECH.slice(0, said().n)}
              ahead={SPEECH.slice(said().n)}
              live={{ at: said().at, every: 200 }}
              height={90}
            />
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
