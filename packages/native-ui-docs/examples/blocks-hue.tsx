/**
 * With a `hue`, Blocks is a block per ticket in four states, each with an
 * `id` to pick: `ask` draws a line around the one that waits for the person,
 * `live` a dot in the one somebody is on. `square` wraps to as many rows as
 * it needs.
 */
import { type Block, Blocks, Card, Column, createSignal, defineApp, Page, Scroll, Text } from '@iii-dev/native-ui'

const TICKETS: Block[] = [
  ...['Create a signing key per endpoint', 'Store signing keys encrypted', 'Sign the raw body'].map(
    (label, i): Block => ({ id: `KAN-${45 + i}`, state: 'done', label }),
  ),
  { id: 'KAN-69', state: 'review', label: 'Delivery log shows the wrong time zone' },
  { id: 'KAN-58', state: 'review', ask: true, label: 'Sign webhook payloads with HMAC-SHA256' },
  { id: 'KAN-62', state: 'doing', live: true, label: 'Rotate signing keys without downtime' },
  { id: 'KAN-64', state: 'doing', label: 'Verify signatures in the Node SDK' },
  { id: 'KAN-67', state: 'todo', label: 'Refuse a payload older than 5 minutes' },
  { id: 'KAN-71', state: 'todo', label: 'Keep a record of who read a signing key' },
]

function Root() {
  const [picked, setPicked] = createSignal<string | null>('KAN-58')
  const ticket = () => TICKETS.find((t) => t.id === picked())
  return (
    <Page title="Signed payloads">
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Card gap={12}>
            <Blocks
              label="3 of 9 tickets done, 1 waits for you"
              size="square"
              hue="blue"
              items={TICKETS}
              selected={picked()}
              onSelect={setPicked}
            />
            <Text role="small">{ticket() ? `${ticket()?.id}: ${ticket()?.label}` : 'Tap a block'}</Text>
          </Card>
          <Blocks label="3 of 9 tickets done" hue="teal" items={TICKETS} />
          <Blocks
            label="44 tickets"
            size="square"
            side={12}
            hue="purple"
            items={Array.from({ length: 44 }, (_, i) => ({ state: i < 24 ? 'done' : 'todo' }))}
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
