/** A DataGrid whose cells have tones: by the row, by what the columns were made with, by a signal read inside. */
import {
  createList,
  createMemo,
  createSignal,
  DataGrid,
  defineApp,
  type GridColumn,
  iii,
  Meter,
  Page,
  Text,
  type Tone,
} from '../../src/index'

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
      <Meter testTag="meter" values={[1, 2]} tones={[null, 'danger']} />
    </Page>
  )
}

/** How many times a cell was asked for. */
let asked = 0
let fails = ''
const tries = (r: Row) => {
  asked++
  if (r.id === fails) throw new Error(`no tries for ${fails}`)
  return r.tries
}
const warm = (r: Row): Tone | null => (r.tries > 0 ? 'warning' : null)
const broken = (r: Row): Tone | null => {
  if (r.id === 'c') throw new Error('no tone for c')
  return warm(r)
}

/** Columns made anew: with the same functions, with others, with one that throws at the last row. */
function Asked() {
  const rows = createList<Row>({ key: 'id', items: ['a', 'b', 'c'].map((id, i) => ({ id, to: id, tries: i + 1 })) })
  const [columns, setColumns] = createSignal<GridColumn<Row>[]>([{ id: 'tries', title: 'tries', value: tries }])
  const [times, setTimes] = createSignal(0)
  iii.on('demo::on-step', {}, (name) => {
    if (name === 'titled') setColumns(([c]) => [{ ...c, title: 'Tries' }])
    if (name === 'warm') setColumns(([c]) => [{ ...c, tone: warm }])
    if (name === 'broken') setColumns(([c]) => [{ ...c, tone: broken }])
    if (name === 'cold') setColumns(([c]) => [{ ...c, tone: undefined }])
    if (name === 'other') setColumns(([c]) => [{ ...c, value: (r: Row) => r.tries * 10 }])
    fails = name === 'late' ? 'bad' : name === 'worse' ? 'a' : ''
    if (name === 'late') rows.splice(0, 0, { id: 'bad', to: 'bad', tries: 0 })
    if (name === 'worse') rows.update('a', { tries: -1 })
    if (name === 'touch') rows.update('a', { tries: 1 + asked })
    if (name === 'count') setTimes(asked)
  })
  return (
    <Page title="Asked">
      <DataGrid testTag="grid" source={rows} columns={columns()} />
      <Text testTag="asked">{String(times())}</Text>
    </Page>
  )
}

defineApp({ catalog: 6, pages: { root: Root, asked: Asked } })
