/**
 * Blocks is a block for each thing: done, being done, to come, or done before
 * this time. `label` says it in words, for a screen reader. `tile` draws them
 * tall, where `w` is how wide one is beside the others.
 */
import { type Block, Blocks, Card, Column, defineApp, Page, Scroll, Text } from '@iii-dev/native-ui'

const ROUND: Block[] = [
  { state: 'past' },
  { state: 'past' },
  { state: 'done' },
  { state: 'done' },
  { state: 'doing' },
  { state: 'todo' },
]
const SCREENS: Block[] = [
  { state: 'done' },
  { state: 'done', hue: 'teal' },
  { state: 'doing', w: 3 },
  { state: 'todo', w: 2 },
]

function Root() {
  return (
    <Page title="Checkout">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card>
            <Column gap={8} padding={12}>
              <Text role="strong">Round 4</Text>
              <Blocks label="2 of 4 screens of this round are drawn" items={ROUND} />
              <Text role="small" tone="secondary">
                2 of 4 drawn
              </Text>
            </Column>
          </Card>
          <Blocks size="tile" label="Two phones, a computer being drawn, a tablet to come" items={SCREENS} />
          <Blocks width={120} label="24 screens" items={Array.from({ length: 24 }, () => ({}))} />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 7, pages: { root: Root } })
