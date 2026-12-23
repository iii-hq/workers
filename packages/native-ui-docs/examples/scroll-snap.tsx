/**
 * With `snap`, a drag comes to rest at a child, at its start or in the middle,
 * and `onSelect(index)` says which. `at` moves it there from the script; the
 * index `onSelect` gave can go straight back into it.
 */
import { Card, Chip, Column, createSignal, defineApp, For, Page, Row, Scroll, Text } from '@iii-dev/native-ui'

const STEPS = [
  { title: 'Open the cart', detail: 'Two items, 175.50' },
  { title: 'Add the coupon', detail: 'WELCOME10 is accepted' },
  { title: 'Press Pay', detail: 'The button waits 4 s' },
  { title: 'The receipt', detail: 'Order 1042' },
]

function Root() {
  const [at, setAt] = createSignal(0)
  return (
    <Page title="Scroll" subtitle={`Step ${at() + 1} of ${STEPS.length}`}>
      <Column gap={16} padding={[16, 0]}>
        <Scroll axis="horizontal" snap="center" gap={12} padding={[0, 16]} at={at()} onSelect={setAt}>
          <For each={STEPS}>
            {(step, i) => (
              <Card width={280} height={180} gap={6}>
                <Text role="micro" tone="muted">
                  {`Step ${i() + 1}`}
                </Text>
                <Text role="title">{step.title}</Text>
                <Text tone="secondary">{step.detail}</Text>
              </Card>
            )}
          </For>
        </Scroll>
        <Row gap={8} justify="center">
          <For each={STEPS}>
            {(_, i) => (
              <Chip selected={at() === i()} onPress={() => setAt(i())}>
                {`${i() + 1}`}
              </Chip>
            )}
          </For>
        </Row>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
