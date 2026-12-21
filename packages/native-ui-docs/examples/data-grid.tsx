/**
 * DataGrid is a table whose rows live on the host, as a List's: a `createList`
 * as its `source`, and `columns` that say how each cell is read and drawn. The
 * header sorts (`onSort`) and a column's summary filters (`onFilter`): the
 * script does both. A compact window has no header: put the filters above.
 */
import {
  createEffect,
  createList,
  createMemo,
  createSignal,
  DataGrid,
  defineApp,
  EmptyState,
  type GridColumn,
  type GridSort,
  Page,
} from '@iii-dev/native-ui'

interface Order {
  key: string
  status: string
  total: number
  paid_at: number | null
  customer: { city: string }
}

const STATUSES = ['paid', 'shipped', 'pending']
const ALL: Order[] = Array.from({ length: 120 }, (_, i) => ({
  key: `order_${1042 - i}`,
  status: STATUSES[(i * 7) % 3],
  total: Math.round(((i * 53) % 700) + 20) + 0.9,
  paid_at: (i * 7) % 3 === 2 ? null : 1797603960000 - i * 660_000,
  customer: { city: ['Recife', 'Porto', 'Austin'][i % 3] },
}))

function Root() {
  const rows = createList<Order>({ key: 'key' })
  const [sort, setSort] = createSignal<GridSort>({ id: 'paid_at', dir: 'desc' })
  const [status, setStatus] = createSignal<string | null>(null)
  const shown = createMemo(() => {
    const { id, dir } = sort()
    const by = (o: Order) => (id === 'city' ? o.customer.city : ((o[id as keyof Order] as string | number | null) ?? 0))
    return ALL.filter((o) => status() === null || o.status === status()).sort(
      (a, b) => (by(a) < by(b) ? -1 : by(a) > by(b) ? 1 : 0) * (dir === 'asc' ? 1 : -1),
    )
  })
  createEffect(() => rows.set(shown()))
  const columns = (): GridColumn<Order>[] => [
    { id: 'key', title: 'Key', width: 140 },
    {
      id: 'status',
      title: 'status',
      type: 'choice',
      options: [
        { value: 'paid', hue: 'green' },
        { value: 'shipped', hue: 'blue' },
        { value: 'pending', hue: 'amber' },
      ],
      summary: {
        kind: 'split',
        parts: STATUSES.map((s) => ({ label: s, value: ALL.filter((o) => o.status === s).length })),
        selected: status() === null ? null : STATUSES.indexOf(status() as string),
      },
    },
    { id: 'total', title: 'total', detail: 'number', decimals: 2 },
    { id: 'paid_at', title: 'paid_at', type: 'time', empty: 'not yet' },
    { id: 'city', title: 'customer.city', value: (o) => o.customer.city },
  ]
  return (
    <Page title="Orders" subtitle={`${shown().length} of ${ALL.length}`}>
      <DataGrid
        weight={1}
        source={rows}
        columns={columns()}
        sort={sort()}
        onSort={(id) => setSort((s) => ({ id, dir: s.id === id && s.dir === 'asc' ? 'desc' : 'asc' }))}
        onFilter={(_, value) => setStatus((s) => (s === value ? null : String(value)))}
        empty={<EmptyState icon="search" title="No orders" description="Take the filter off to see them." />}
      />
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
