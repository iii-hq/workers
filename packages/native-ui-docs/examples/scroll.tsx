/**
 * Scroll makes its content scroll, down (`axis="vertical"`) or across. A
 * vertical one can pull to refresh: `onRefresh`, with `refreshing` while the work runs.
 */
import { Card, Chip, Column, createSignal, defineApp, For, ListRow, Page, Scroll, Text } from '@iii-dev/native-ui'

const FILTERS = ['All', 'Open', 'Mine', 'Review', 'Blocked', 'Done', 'Archived', 'Drafts', 'Starred']

function Root() {
  const [filter, setFilter] = createSignal(0)
  const [refreshing, setRefreshing] = createSignal(false)
  const [loads, setLoads] = createSignal(1)
  const refresh = () => {
    setRefreshing(true)
    setTimeout(() => {
      setLoads(loads() + 1)
      setRefreshing(false)
    }, 900)
  }
  return (
    <Page title="Scroll" subtitle={`Loaded ${loads()} times`}>
      <Column weight={1} gap={0}>
        <Scroll axis="horizontal" gap={6} padding={[8, 16]}>
          <For each={FILTERS}>
            {(name, i) => (
              <Chip selected={filter() === i()} onPress={() => setFilter(i())}>
                {name}
              </Chip>
            )}
          </For>
        </Scroll>
        <Scroll weight={1} gap={8} padding={16} refreshing={refreshing()} onRefresh={refresh}>
          <Text role="small" tone="muted">
            Pull down to refresh. The chips above scroll sideways.
          </Text>
          <For each={Array.from({ length: 12 }, (_, i) => i + 1)}>
            {(n) => (
              <Card>
                <ListRow
                  title={`${FILTERS[filter()]} item ${n}`}
                  subtitle={`Loaded ${loads()} times`}
                  icon="file-text"
                />
              </Card>
            )}
          </For>
        </Scroll>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
