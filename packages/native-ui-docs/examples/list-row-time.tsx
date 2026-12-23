/**
 * Catalogue 5's ListRow: `time` (epoch ms, written by the host in a column of
 * its own, in `zone`), `hue` (a dot before the title), and a tree with
 * `depth`, `expandable` and `expanded` (the script keeps what is open).
 */
import { Column, createSignal, Divider, defineApp, ListRow, Page, Scroll, Show } from '@iii-dev/native-ui'

const MIN = 60_000

function Root() {
  const now = Date.now()
  const [open, setOpen] = createSignal(true)
  return (
    <Page title="Rows with a time">
      <Scroll weight={1}>
        <Column padding={[8, 0]}>
          <ListRow time={now - 11 * MIN} hue="blue" title="Sync inventory" subtitle="Passed in 1.2 s" />
          <ListRow time={now - 4 * MIN} title="Charge the cards" subtitle="No hue: the title lines up" />
          <Divider now />
          <ListRow
            time={now + 34 * MIN}
            timeTone="warning"
            hue="green"
            title="Back up Postgres"
            subtitle="Starts with another"
          />
          <ListRow time={now + 34 * MIN} timeTone="warning" hue="purple" title="Clean old sessions" />
          <Divider />
          <ListRow title="console runs" expandable expanded={open()} onPress={() => setOpen((v) => !v)} />
          <Show when={open()}>
            <ListRow depth={1} title="Yesterday" />
            <ListRow depth={1} title="Older than 3 days" />
          </Show>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
