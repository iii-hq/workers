/**
 * Road is where one thing is between its start and its end: a line up to now,
 * a diamond on the day it is due, a disc on the day it will land. Landing
 * after the day it is due is late; on the same day the diamond stands for
 * both. The words are the script's, and `label` has to say it all.
 */
import { Button, Card, Column, createSignal, defineApp, For, Page, Road, Row, Scroll, Text } from '@iii-dev/native-ui'

const DAY = 86_400_000
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
const inDays = (n: number) => Date.now() + n * DAY
function dateOf(at: number) {
  const d = new Date(at)
  return `${MONTHS[d.getUTCMonth()]} ${d.getUTCDate()}`
}
const says = (off: number) =>
  off === 0 ? 'on the day' : `${Math.abs(off)} ${Math.abs(off) === 1 ? 'day' : 'days'} ${off > 0 ? 'late' : 'early'}`

function Root() {
  const [off, setOff] = createSignal(2)
  const roads = () => [
    { name: 'Signed payloads', hue: 'blue' as const, from: -14, due: 5, lands: 5 + off() },
    { name: 'Last details', hue: 'teal' as const, from: -9, due: 8, lands: 7 },
    { name: 'Open to all', hue: 'rose' as const, from: 6, due: 20, lands: 20 },
  ]
  return (
    <Page title="When it lands">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <For each={roads()}>
            {(r) => (
              <Card>
                <Column gap={10}>
                  <Row justify="spaceBetween">
                    <Text role="strong">{r.name}</Text>
                    <Text role="small" tone={r.lands > r.due ? 'attention' : 'success'}>
                      {says(r.lands - r.due)}
                    </Text>
                  </Row>
                  <Road
                    label={`Due ${dateOf(inDays(r.due))}, lands ${dateOf(inDays(r.lands))}, ${says(r.lands - r.due)}`}
                    hue={r.hue}
                    from={inDays(r.from)}
                    due={inDays(r.due)}
                    lands={inDays(r.lands)}
                    words={{
                      now: 'Today',
                      due: `Due ${dateOf(inDays(r.due))}`,
                      lands: r.lands === r.due ? undefined : `Lands ${dateOf(inDays(r.lands))}`,
                    }}
                  />
                </Column>
              </Card>
            )}
          </For>
          <Row gap={8}>
            <Button small kind="soft" onPress={() => setOff((n) => n - 1)}>
              A day sooner
            </Button>
            <Button small kind="soft" onPress={() => setOff((n) => n + 1)}>
              A day later
            </Button>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
