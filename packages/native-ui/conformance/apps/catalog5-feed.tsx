/**
 * Catalogue 5 inside a List template: the ListRow's time, hue and depth, a
 * Countdown, a Diff and a ValueView bound to the item's fields. What a Diff
 * or a ValueView is bound to travels in its box; a missing field is not set.
 * The Countdown of an item sends its `end` with the item's key.
 */
import {
  type Bound,
  Column,
  Countdown,
  createList,
  Diff,
  defineApp,
  type Hue,
  type JsonValue,
  List,
  ListRow,
  Page,
  ValueView,
} from '@iii-dev/native-ui'

const NOW = Date.UTC(2026, 11, 18, 14, 26)

interface Change {
  id: string
  at: number
  key: string
  hue: Hue
  depth: number
  expires: number | null
  before?: JsonValue
  after?: JsonValue
  who: JsonValue
}

const CHANGES: Change[] = [
  {
    id: 'c3',
    at: NOW - 12_000,
    key: 'orders/order_1042',
    hue: 'blue',
    depth: 0,
    expires: NOW + 5_000,
    before: { status: 'packed', total: 189.9 },
    after: { status: 'shipped', total: 189.9 },
    who: 'orders-api',
  },
  {
    id: 'c2',
    at: NOW - 65_000,
    key: 'sessions/sess_84f2',
    hue: 'green',
    depth: 1,
    expires: NOW + 60_000,
    after: null,
    who: { $item: 'key' },
  },
  { id: 'c1', at: NOW - 90_000, key: 'cron/lock', hue: 'rose', depth: 0, expires: null, before: ['a', 'b'], who: 7 },
]

function Root() {
  const changes = createList<Change>({ key: 'id', items: CHANGES })
  return (
    <Page title="Feed">
      <List
        testTag="feed"
        weight={1}
        source={changes}
        templates={[
          (row: Bound<Change>) => (
            <Column>
              <ListRow testTag="row" title={row.key} time={row.at} hue={row.hue} depth={row.depth} />
              <Countdown
                testTag="ttl"
                until={row.expires}
                kind="text"
                role="small"
                onEnd={(c: Change) => void changes.remove(c.id)}
              />
              <Diff testTag="diff" before={row.before} after={row.after} />
              <ValueView testTag="who" value={row.who} dense />
            </Column>
          ),
        ]}
      />
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
