/** A DataGrid whose cells have tones: by the row, by what the columns were made with, by a signal read inside. */
import { createList, createMemo, createSignal, DataGrid, defineApp, type GridColumn, iii, Page } from '../../src/index'

interface Row {
  id: string
  to: string
  tries: number
}

const plain: GridColumn<Row>[] = [
  { id: 'to', title: 'to' },
  { id: 'tries', title: 'tries' },
]

function Root() {
  const rows = createList<Row>({
    key: 'id',
    items: [
      { id: 'a', to: 'Mira', tries: 1 },
      { id: 'b', to: 'Leo', tries: 5 },
      { id: 'c', to: 'Ana', tries: 3 },
    ],
  })
  const [limit, setLimit] = createSignal(5)
  const [toned, setToned] = createSignal(true)
  // The function reads the signal itself: running it again says what it gives now, not what the host has.
  const columns = createMemo<GridColumn<Row>[]>(() => {
    limit()
    if (!toned()) return plain
    return [plain[0], { ...plain[1], tone: (r) => (r.tries >= limit() ? 'danger' : null) }]
  })
  iii.on('demo::on-step', {}, (name) => {
    if (name === 'try') rows.update('c', { tries: 6 })
    if (name === 'fixed') rows.update('b', { tries: 0 })
    if (name === 'limit') setLimit(3)
    if (name === 'plain') setToned(false)
  })
  return (
    <Page title="Tones">
      <DataGrid testTag="grid" source={rows} columns={columns()} />
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root } })
