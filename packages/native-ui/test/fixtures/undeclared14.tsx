/** Everything catalogue 14 added to a type, in an app that says nothing of it. */
import { createList, defineApp, FileView, List, ListRow, Page } from '@iii-dev/native-ui'

const source = createList({ key: 'key', items: [{ key: 'a', into: true }] })

defineApp({
  catalog: 12,
  pages: {
    root: () => (
      <Page title="Week">
        <List
          testTag="files"
          source={source}
          follow
          order={[{ field: 'key' }]}
          typeAhead="key"
          checked={[]}
          dragGroup="files"
          dropField="into"
          resize={[160, 480]}
          onSelect={() => {}}
          onCheck={() => {}}
          onCommit={() => {}}
          templates={[(row) => <ListRow title={row.key} titleCut="middle" />]}
        />
        <FileView name="Notes.md" nearby={{ fn: 'demo::read', field: 'key', folder: '' }} />
      </Page>
    ),
  },
})
