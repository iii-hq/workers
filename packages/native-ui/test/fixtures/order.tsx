/** Lists of a `For` whose rows change places: nothing, one node and several after them, in fragments, and in a slot. */
import { Button, Column, createSignal, defineApp, For, Page, Text, TextField } from '@iii-dev/native-ui'

function Root() {
  const [rows, setRows] = createSignal<string[]>([])
  const Rows = () => <For each={rows()}>{(id) => <Text testTag={`row-${id}`}>{id}</Text>}</For>
  return (
    <Page title="Order" actions={<For each={rows()}>{(id) => <Button testTag={`row-${id}`}>{id}</Button>}</For>}>
      {/* Every list of ids in what is typed is set in its turn, all in one update. */}
      <TextField
        testTag="set"
        value=""
        onChange={(text: string) => {
          for (const next of JSON.parse(text) as string[][]) setRows(next)
        }}
      />
      <Column testTag="last">
        <Text testTag="head">head</Text>
        <Rows />
      </Column>
      <Column testTag="one-after">
        <Rows />
        <Text testTag="tail-1">tail</Text>
      </Column>
      <Column testTag="several-after">
        <Text testTag="head">head</Text>
        <Rows />
        <Text testTag="tail-1">tail</Text>
        <Text testTag="tail-2">tail</Text>
        <Text testTag="tail-3">tail</Text>
      </Column>
      <Column testTag="pairs">
        <For each={rows()}>
          {(id) => (
            <>
              <Text testTag={`row-${id}`}>{id}</Text>
              <Text testTag={`under-${id}`}>{id}</Text>
            </>
          )}
        </For>
        <Text testTag="tail-1">tail</Text>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
