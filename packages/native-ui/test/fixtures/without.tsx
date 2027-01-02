/** An app that says it does without catalogue 12, and uses a piece of it all the same. */
import { createList, defineApp, FileFace, List, Page } from '@iii-dev/native-ui'

const source = createList({ key: 'key', items: [{ key: 'a' }] })

defineApp({
  catalog: 14,
  without: [12, 13],
  pages: {
    root: () => (
      <Page title="Week">
        <FileFace testTag="face" name="quay.png" />
        <List testTag="files" follow source={source} templates={[() => null]} />
      </Page>
    ),
  },
})
