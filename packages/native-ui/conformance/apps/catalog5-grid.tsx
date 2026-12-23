/**
 * Catalogue 5, DataGrid: rows from a createList source, projected into one
 * cell per column; columns with a summary of each kind. A tap on a title
 * sorts, one on a summary's part filters, one on a row selects it, and the
 * end of the rows loads more; an observed event changes one row.
 */
import {
  createList,
  createMemo,
  createSignal,
  DataGrid,
  defineApp,
  type GridColumn,
  type GridSort,
  iii,
  type JsonValue,
  Page,
  Text,
} from '@iii-dev/native-ui'

interface Order {
  key: string
  status: string
  total: number | null
  paid: boolean
  updated: number
  items: { sku: string; qty: number }[]
  customer: { name: string; city: string; since: number; vip: boolean }
}

const NOW = Date.UTC(2026, 11, 18, 14, 26)
const order = (i: number): Order => ({
  key: `order_${1042 - i}`,
  status: ['shipped', 'paid', 'packed'][i % 3],
  total: i === 2 ? null : 189.9 - i * 20,
  paid: i % 2 === 0,
  updated: NOW - i * 3_600_000,
  items: Array.from({ length: i }, (_, n) => ({ sku: `SKU-${n}`, qty: 1 })),
  customer: { name: 'Ana Lima', city: 'Recife', since: 2024, vip: false },
})

const ROWS = [0, 1, 2, 3].map(order)
const SORTS: Record<string, (o: Order) => string | number> = { key: (o) => o.key, total: (o) => o.total ?? -1 }
const town = (o: Order) => o.customer.city

function Root() {
  const rows = createList<Order>({ key: 'key', items: ROWS })
  const [all, setAll] = createSignal(ROWS)
  const [sort, setSort] = createSignal<GridSort>({ id: 'key', dir: 'desc' })
  const [status, setStatus] = createSignal<JsonValue>(null)
  const [picked, setPicked] = createSignal<string | number>()
  const show = () => {
    const by = SORTS[sort().id]
    const sign = sort().dir === 'desc' ? -1 : 1
    const kept = all().filter((o) => status() === null || o.status === status())
    rows.set(kept.sort((a, b) => (by(a) < by(b) ? -sign : by(a) > by(b) ? sign : 0)))
  }
  iii.on('demo::on-order-changed', {}, (changed) => {
    const next = changed as unknown as Order
    setAll((list) => list.map((o) => (o.key === next.key ? next : o)))
    show()
  })
  const parts = ['shipped', 'paid', 'packed'].map((s, i) => ({
    value: ROWS.filter((o) => o.status === s).length,
    label: s,
    hue: (['green', 'blue', 'amber'] as const)[i],
  }))
  const columns = createMemo((): GridColumn<Order>[] => [
    { id: 'key', title: 'Key', width: 160 },
    {
      id: 'status',
      title: 'status',
      detail: 'choice',
      type: 'choice',
      options: [{ value: 'shipped', hue: 'green' }, { value: 'paid', hue: 'blue' }, 'packed'],
      summary: { kind: 'split', parts, selected: parts.findIndex((p) => p.label === status()) },
    },
    {
      id: 'total',
      title: 'total',
      detail: 'number',
      type: 'number',
      decimals: 2,
      empty: 'not yet',
      summary: {
        kind: 'bars',
        hue: 'purple',
        parts: [
          { value: 1, label: '0 to 150', filter: { gte: 0, lt: 150 } },
          { value: 2, label: '150 to 300', filter: { gte: 150, lt: 300 } },
        ],
      },
    },
    { id: 'paid', title: 'paid', type: 'toggle', sortable: false },
    { id: 'updated', title: 'updated', type: 'time', summary: { kind: 'text', text: 'last 4 hours' } },
    { id: 'items', title: 'items' },
    { id: 'customer', title: 'customer' },
    { id: 'city', title: 'city', value: town },
  ])
  return (
    <Page title="Grid">
      <DataGrid
        testTag="grid"
        weight={1}
        source={rows}
        columns={columns()}
        sort={sort()}
        selected={picked()}
        onSort={(id) => {
          if (!SORTS[id]) return
          setSort((s) => ({ id, dir: s.id === id && s.dir === 'asc' ? 'desc' : 'asc' }))
          show()
        }}
        onFilter={(id, value) => {
          if (id === 'status') setStatus((s) => (s === value ? null : value))
          show()
        }}
        onSelect={setPicked}
        onEndReached={() => {
          setAll((list) => [...list, order(list.length)])
          show()
        }}
        empty={<Text>No orders</Text>}
        footer={<Text testTag="count">{`${rows.items().length} orders`}</Text>}
      />
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
