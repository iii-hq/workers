/** Catalogue 5's edges: what the SDK does around the new controls, boxes and rows. */
import {
  type Bound,
  Column,
  Countdown,
  createList,
  createSignal,
  createStore,
  DataGrid,
  Dial,
  Diff,
  defineApp,
  type GridColumn,
  iii,
  type JsonValue,
  List,
  Page,
  Slider,
  Text,
  TimePicker,
  ValueView,
} from '../../src/index'

interface Row {
  id: string
  n: number
  text: string
  nested: { deep: { value: number } }
}
const row = (n: number): Row => ({ id: `r${n}`, n, text: 'x'.repeat(n), nested: { deep: { value: n * 10 } } })

let projected = 0
const double = (r: Row) => {
  projected++
  return r.n * 2
}
/** The same as `double` for the second row only. */
const four = (_: Row) => 4

function Root() {
  const [log, setLog] = createSignal<string[]>([])
  const add = (line: string) => setLog((l) => [...l, line])
  const [value, setValue] = createSignal<JsonValue | undefined>(undefined)
  const [order, setOrder] = createStore({ status: 'paid', customer: { name: 'Ana' } })
  const [until, setUntil] = createSignal<number | null>(5000)
  const rows = createList<Row>({ key: 'id', items: [1, 2, 301].map(row) })
  const [column, setColumn] = createSignal<(r: Row) => number>(double)
  const columns = (): GridColumn<Row>[] => [
    { id: 'n', title: 'n' },
    { id: 'twice', title: 'twice', value: column() },
    { id: 'text', title: 'text' },
    { id: 'nested', title: 'nested' },
    { id: 'deep', title: 'deep', value: (r) => r.nested.deep.value },
    { id: 'missing', title: 'missing' },
  ]
  iii.on('demo::on-step', {}, (step) => {
    switch (step) {
      case 'value-null':
        return setValue(null)
      case 'value-object':
        return setValue({ $item: 'x', list: [1, [2]] })
      case 'value-unset':
        return setValue(undefined)
      case 'store':
        return setOrder('customer', 'name', 'Bia')
      case 'until':
        return setUntil(20_000)
      case 'no-until':
        return setUntil(null)
      case 'four':
        return setColumn(() => four)
      case 'row':
        projected = 0
        return rows.update('r2', { n: 3 })
      case 'projected':
        return add(`projected ${projected}`)
    }
  })
  return (
    <Page title="Edges">
      <Column>
        <Slider testTag="both" value={10} onChange={(v) => add(`change ${v}`)} onCommit={(v) => add(`commit ${v}`)} />
        <Slider testTag="change-only" value={10} onChange={() => {}} />
        <Slider testTag="level" value={10} />
        <Dial testTag="dial" value={600} onChange={(v) => add(`dial ${v}`)} />
        <TimePicker testTag="picker" value="09:00" step={30} min="08:00" max="18:00" onChange={(v) => add(v)} />
        <ValueView testTag="value" value={value()} />
        <Diff testTag="store" before={{ status: 'new' }} after={order} />
        <Countdown testTag="count" until={until()} onEnd={() => add('end')} />
        <DataGrid testTag="grid" source={rows} columns={columns()} empty={<Text>none</Text>} />
        <Text testTag="log">{log().join(', ')}</Text>
      </Column>
    </Page>
  )
}

interface Entry {
  id: string
  value: JsonValue
}

/** A template that reads inside a field a Diff takes whole. */
function Conflict() {
  const list = createList<Entry>({ key: 'id', items: [{ id: 'a', value: { status: 'x' } }] })
  return (
    <List
      testTag="list"
      source={list}
      templates={[
        (r: Bound<Entry>) => (
          <Column>
            <Diff after={r.value} />
            <Text>{(r.value as unknown as Bound<{ status: string }>).status}</Text>
          </Column>
        ),
      ]}
    />
  )
}

defineApp({ catalog: 5, pages: { root: Root, conflict: Conflict } })
