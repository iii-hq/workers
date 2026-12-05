/**
 * Card groups content on a raised surface. With `onPress` the whole card is a
 * button; `selected` outlines it; `tone` (catalogue 3) flags what it is about.
 */
import {
  Badge,
  Card,
  Column,
  createSignal,
  defineApp,
  For,
  Icon,
  Page,
  Row,
  Scroll,
  Text,
  type Tone,
} from '@iii-dev/native-ui'

const PLANS = [
  { name: 'Hobby', price: '$0', note: 'One worker, local only' },
  { name: 'Team', price: '$20', note: 'Shared engines and agents' },
]

const TONES: [Tone, string, string][] = [
  ['attention', 'A question is waiting', 'Claude asks which branch to use.'],
  ['danger', 'The build failed', 'esbuild: Could not resolve "react".'],
  ['success', 'Merged', 'PR #1949 is in main.'],
  ['warning', 'Disk almost full', '92% of 256 GB used.'],
  ['accent', 'New', 'The catalogue 3 is out.'],
  ['muted', 'Archived', 'Read only.'],
]

function Root() {
  const [plan, setPlan] = createSignal(0)
  const [held, setHeld] = createSignal('')
  return (
    <Page title="Card">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            onPress and selected
          </Text>
          <Row gap={10}>
            <For each={PLANS}>
              {(p, i) => (
                <Card
                  weight={1}
                  gap={4}
                  selected={plan() === i()}
                  onPress={() => setPlan(i())}
                  onLongPress={() => setHeld(p.name)}
                >
                  <Row align="center" gap={6}>
                    <Text role="strong" weight={1}>
                      {p.name}
                    </Text>
                    {plan() === i() ? <Icon name="circle-check" tone="accent" /> : null}
                  </Row>
                  <Text role="title">{p.price}</Text>
                  <Text role="small" tone="muted">
                    {p.note}
                  </Text>
                </Card>
              )}
            </For>
          </Row>
          <Text role="small" tone="muted">
            {held() ? `Long press on ${held()}` : 'Press a plan, or press and hold one'}
          </Text>
          <Text role="micro" tone="muted">
            tone (catalogue 3)
          </Text>
          <For each={TONES}>
            {([tone, title, detail]) => (
              <Card tone={tone} gap={2}>
                <Row align="center" gap={8}>
                  <Text role="strong" weight={1}>
                    {title}
                  </Text>
                  <Badge>{tone}</Badge>
                </Row>
                <Text role="small" tone="secondary">
                  {detail}
                </Text>
              </Card>
            )}
          </For>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
