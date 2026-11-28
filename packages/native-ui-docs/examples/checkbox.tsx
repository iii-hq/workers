/**
 * Checkbox is a box with its label (the children). `strike` crosses out a done
 * to-do; `indeterminate` shows a dash when only some of a group are checked.
 */
import { Card, Checkbox, Column, createSignal, Divider, defineApp, For, Page, Scroll, Text } from '@iii-dev/native-ui'

const TODOS = ['Write the examples', 'Build them with buildNativeUi', 'Check both themes', 'Ship the docs']

function Root() {
  const [done, setDone] = createSignal<boolean[]>([true, false, false, false])
  const set = (i: number, checked: boolean) => setDone(done().map((d, j) => (j === i ? checked : d)))
  const count = () => done().filter(Boolean).length
  return (
    <Page title="Checkbox" subtitle={`${count()} of ${TODOS.length} done`}>
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Card gap={8}>
            <Checkbox
              checked={count() === TODOS.length}
              indeterminate={count() > 0 && count() < TODOS.length}
              onChange={(checked) => setDone(TODOS.map(() => checked))}
            >
              All
            </Checkbox>
            <Divider />
            <For each={TODOS}>
              {(todo, i) => (
                <Checkbox testTag={`todo-${i()}`} strike checked={done()[i()]} onChange={(c) => set(i(), c)}>
                  {todo}
                </Checkbox>
              )}
            </For>
          </Card>
          <Text role="micro" tone="muted">
            Disabled
          </Text>
          <Checkbox checked enabled={false}>
            Accepted the terms
          </Checkbox>
          <Checkbox enabled={false}>Not available</Checkbox>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
