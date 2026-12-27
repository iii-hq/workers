/**
 * `kind="words"` compares texts people wrote: one text, with what went struck
 * through and what came marked, found word by word by the host. `role` is the
 * text's size. An object's fields are each a paragraph under their path.
 */
import { Column, Diff, defineApp, Page, Scroll, Text } from '@iii-dev/native-ui'

const BEFORE = 'Client prefers deliveries on Monday mornings, never by phone.'
const AFTER = 'Client prefers deliveries on Friday mornings, and a message before.'

function Root() {
  return (
    <Page title="Diff">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            Corrected
          </Text>
          <Diff kind="words" before={BEFORE} after={AFTER} />
          <Text role="micro" tone="muted">
            Larger
          </Text>
          <Diff kind="words" role="large" before="Ship it on Thursday." after="Ship it on Friday, after lunch." />
          <Text role="micro" tone="muted">
            Fields of an object
          </Text>
          <Diff
            kind="words"
            before={{ text: 'The shop closes at 18:00.', uses: 3 }}
            after={{ text: 'The shop closes at 19:00.', uses: 4 }}
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
