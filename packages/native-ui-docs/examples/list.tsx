/**
 * List draws many items from a `createList` source through row templates: no
 * node per item. A `kind` field picks the template; handlers get the item first.
 */
import {
  Badge,
  type BadgeVariant,
  Column,
  createList,
  createSignal,
  defineApp,
  EmptyState,
  IconButton,
  type IconName,
  List,
  ListRow,
  Page,
  Spinner,
  Text,
} from '@iii-dev/native-ui'

interface Item {
  id: number
  /** 0: a run (the first template), 1: a day header (the second). */
  kind: 0 | 1
  title: string
  subtitle: string
  icon: IconName
  status: string
  variant: BadgeVariant
}

const STATES: [string, BadgeVariant, IconName][] = [
  ['passed', 'ok', 'circle-check'],
  ['running', 'accent', 'loader-circle'],
  ['failed', 'alert', 'circle-x'],
  ['queued', 'default', 'clock'],
]
const MAX = 60

function page(from: number, count: number): Item[] {
  const out: Item[] = []
  for (let n = from; n < from + count; n++) {
    if (n % 8 === 0) {
      out.push({
        id: -n - 1,
        kind: 1,
        title: `Day ${n / 8 + 1}`,
        subtitle: '',
        icon: 'calendar',
        status: '',
        variant: 'default',
      })
    }
    const [status, variant, icon] = STATES[(n * 7) % STATES.length]
    out.push({
      id: n,
      kind: 0,
      title: `Run #${1000 + n}`,
      subtitle: `main · ${n % 3 ? 'push' : 'schedule'}`,
      icon,
      status,
      variant,
    })
  }
  return out
}

function Root() {
  const runs = createList<Item>({ key: 'id', kind: 'kind', items: page(0, 16) })
  const [loaded, setLoaded] = createSignal(16)
  const [loading, setLoading] = createSignal(false)
  const [selected, setSelected] = createSignal('Tap a run')
  const more = () => {
    if (loading() || loaded() >= MAX) return
    setLoading(true)
    setTimeout(() => {
      runs.splice(runs.items().length, 0, ...page(loaded(), 12))
      setLoaded(loaded() + 12)
      setLoading(false)
    }, 600)
  }
  let next = 1
  const add = () => {
    runs.splice(0, 0, {
      id: 10_000 + next,
      kind: 0,
      title: `Run #${2000 + next}`,
      subtitle: 'main · manual',
      icon: 'clock',
      status: 'queued',
      variant: 'default',
    })
    next++
  }
  return (
    <Page
      title="List"
      subtitle={selected()}
      actions={
        <>
          <IconButton icon="plus" label="Add a run" onPress={add} />
          <IconButton icon="trash-2" label="Clear" onPress={() => runs.set([])} />
        </>
      }
    >
      <List
        testTag="list"
        weight={1}
        source={runs}
        dividers
        onEndReached={more}
        header={
          <Text role="small" tone="muted" padding={[8, 16]}>
            {`${runs.items().filter((r) => r.kind === 0).length} runs. Scroll down to load more (up to ${MAX}).`}
          </Text>
        }
        footer={
          <Column padding={12} align="center">
            {loading() ? (
              <Spinner size={16} />
            ) : (
              <Text role="small" tone="faint">
                {loaded() >= MAX ? 'The end' : ' '}
              </Text>
            )}
          </Column>
        }
        empty={<EmptyState icon="list" title="No runs" description="Add one with the + button." />}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              icon={row.icon}
              onPress={(item: Item) => setSelected(`${item.title}, ${item.status}`)}
              trailing={<Badge variant={row.variant}>{row.status}</Badge>}
            />
          ),
          (row) => (
            <Text role="micro" tone="muted" padding={[12, 16, 4, 16]}>
              {row.title}
            </Text>
          ),
        ]}
      />
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
