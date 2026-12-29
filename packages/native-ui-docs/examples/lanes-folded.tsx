/**
 * `marks` stand before the titles of a Lanes, and `folded` makes a strip of a
 * lane: a tap on it is `onSelect`, and the script opens it. A card can be
 * dropped on the strip. On a phone, one lane at a time, nothing is folded.
 */
import { Button, Card, Column, createSignal, defineApp, For, Lanes, Page, Text } from '@iii-dev/native-ui'

const LANES = [
  { title: 'To do', tickets: ['Refuse a payload older than 5 minutes', 'Filter deliveries by status'] },
  { title: 'In progress', tickets: ['Rotate signing keys without downtime'] },
  { title: 'In review', tickets: ['Sign webhook payloads with HMAC-SHA256'] },
  { title: 'Done', tickets: ['Show the signing key only once', 'Store signing keys encrypted'] },
]

function Root() {
  const [lane, setLane] = createSignal(1)
  const [folded, setFolded] = createSignal([false, false, false, true])
  return (
    <Page
      title="Webhooks v2"
      actions={
        <Button small kind="soft" onPress={() => setFolded([false, false, false, true])}>
          Fold Done
        </Button>
      }
    >
      <Column weight={1} padding={[8, 16]}>
        <Lanes
          weight={1}
          laneWidth={200}
          titles={LANES.map((l) => l.title)}
          counts={LANES.map((l) => String(l.tickets.length))}
          marks={[
            { state: 'todo', hue: 'blue' },
            { state: 'doing', hue: 'blue' },
            { state: 'review', hue: 'blue' },
            { icon: 'circle-check', tone: 'success' },
          ]}
          folded={folded()}
          selected={lane()}
          onSelect={(i) => {
            setLane(i)
            setFolded((all) => all.map((v, at) => v && at !== i))
          }}
        >
          <For each={LANES}>
            {(l) => (
              <Column gap={8} padding={[8, 0]}>
                <For each={l.tickets}>
                  {(title) => (
                    <Card>
                      <Text>{title}</Text>
                    </Card>
                  )}
                </For>
              </Column>
            )}
          </For>
        </Lanes>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
