/** Makes any component of the catalogue: the build can't tell which ones, and the page `one` makes the one it is asked for. */
import * as Ui from '@iii-dev/native-ui'

const { Column, createList, defineApp, Text } = Ui
const rows = createList({ key: 'id', items: [{ id: 'a' }] })
/** What those that show a list can't be without. */
const NEEDS: Record<string, object> = {
  List: { source: rows, children: () => <Text>One</Text> },
  DataGrid: { source: rows, columns: [{ id: 'id', title: 'Id' }] },
  Mosaic: { source: rows, piece: () => <Text>One</Text> },
}
const Made = (props: { name: string }) => {
  const Component = (Ui as unknown as Record<string, typeof Column>)[props.name]
  return <Component testTag="made" {...NEEDS[props.name]} />
}

defineApp({
  catalog: 6,
  pages: {
    root: () => <Text>Every one</Text>,
    one: ({ params }) => (
      <Column>
        <Made name={String(params.name ?? 'Text')} />
      </Column>
    ),
  },
})
