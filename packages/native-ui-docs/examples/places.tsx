/**
 * Places shows one thing in the place it is in, out of a few. The other
 * places are buttons: ask the worker to move the thing, and set `at` once it
 * did.
 */
import { createSignal, defineApp, Page, Places, Text } from '@iii-dev/native-ui'

const Root = () => {
  const [at, setAt] = createSignal(1)
  return (
    <Page title="Order 1042">
      <Places titles={['Packed', 'On its way', 'At the door']} at={at()} padding={16} onSelect={setAt}>
        <Text role="strong" maxLines={2}>
          Two harbour mugs for Ana
        </Text>
        <Text role="small" tone="muted">
          {['Waits for the van', 'Leo has it', 'Arrived at 14:20'][at()]}
        </Text>
      </Places>
    </Page>
  )
}

defineApp({ catalog: 10, pages: { root: Root } })
