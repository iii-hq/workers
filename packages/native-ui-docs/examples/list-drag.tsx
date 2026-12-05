/**
 * Drag and drop between Lists: a long press lifts an item; it can land in any
 * List with the same `dragGroup` (its own: a reorder), whose `onDrop` moves it.
 */
import {
  batch,
  Column,
  createList,
  createSignal,
  defineApp,
  type Hue,
  Icon,
  List,
  ListRow,
  type ListSource,
  type NodeRef,
  Page,
  StatusDot,
  Text,
} from '@iii-dev/native-ui'

interface Task {
  id: string
  title: string
  hue: Hue
}

const task = (id: string, title: string, hue: Hue): Task => ({ id, title, hue })

function Root() {
  const lists: ListSource<Task>[] = [
    createList<Task>({
      key: 'id',
      items: [
        task('t1', 'Write the props table', 'blue'),
        task('t2', 'Chart readout', 'purple'),
        task('t3', 'Icons page', 'teal'),
      ],
    }),
    createList<Task>({
      key: 'id',
      items: [task('t4', 'Dark theme', 'amber'), task('t5', 'llms.txt', 'green')],
    }),
  ]
  const refs: (NodeRef | undefined)[] = []
  const [last, setLast] = createSignal('Press and hold a task, then drag it')
  // Take the item out of the List it came from and put it at `index`, in one batch.
  const dropInto = (to: number) => (key: string | number, index: number, source: NodeRef | null) => {
    const from = source ? refs.indexOf(source) : -1
    const item = from < 0 ? undefined : lists[from].get(key)
    if (!item) return
    batch(() => {
      lists[from].remove(key)
      lists[to].splice(index, 0, item)
      setLast(`${item.title}: ${from === to ? 'moved' : `list ${from + 1} → list ${to + 1}`}, at ${index}`)
    })
  }
  const titles = ['To do', 'Done']
  return (
    <Page title="Drag and drop" subtitle={last()}>
      <Column weight={1} gap={0}>
        {titles.map((title, i) => (
          <Column weight={1} gap={0}>
            <Text role="micro" tone="muted" padding={[12, 16, 4, 16]}>
              {`${title} (${lists[i].items().length})`}
            </Text>
            <List
              ref={(node) => {
                refs[i] = node
              }}
              weight={1}
              source={lists[i]}
              dividers
              dragGroup="tasks"
              onDrop={dropInto(i)}
              empty={
                <Text role="small" tone="faint" padding={16}>
                  Drop a task here
                </Text>
              }
              templates={[
                (row) => (
                  <ListRow
                    title={row.title}
                    leading={<StatusDot hue={row.hue} size={10} />}
                    trailing={<Icon name="grip-vertical" tone="faint" />}
                  />
                ),
              ]}
            />
          </Column>
        ))}
      </Column>
    </Page>
  )
}

defineApp({ catalog: 2, pages: { root: Root } })
