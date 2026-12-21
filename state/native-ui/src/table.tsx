/** A scope whose values look alike, as a table that says what is in each column (board S7). */

import {
  Button,
  Checkbox,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  DataGrid,
  Divider,
  For,
  type GridColumn,
  type GridSort,
  iii,
  type JsonValue,
  Meter,
  type NodeRef,
  Row,
  Sheet,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { setView, viewOf } from './device'
import { type Search, useSearch } from './find'
import { clip, count, plural } from './format'
import { Rest } from './keys'
import { KeyPanel } from './panel'
import type { ScopeData } from './scope'
import {
  comparison,
  type Entry,
  type Filter,
  fieldOf,
  KEY_COLUMN,
  passes,
  sameFilter,
  sortRows,
  tableOf,
} from './shape'
import { Named } from './ui'

/** Rows the grid gets at a time: it asks for more as the person reaches the end. */
const PAGE = 100

export interface TableState {
  data: ScopeData
  search: Search
  rows(): readonly Entry[]
  table(): ReturnType<typeof tableOf>
  text(): string
  type(text: string): void
  filter(): Filter | null
  setFilter(filter: Filter | null): void
  sort(): GridSort
  setSort(sort: GridSort): void
}

export function useTable(data: ScopeData): TableState {
  const [text, setText] = createSignal('')
  const [filter, setFilter] = createSignal<Filter | null>(null)
  // As the worker reads them: the greatest keys first, the newest of keys that grow.
  const [sort, setSort] = createSignal<GridSort>({ id: KEY_COLUMN, dir: 'desc' })
  const table = createMemo(() => tableOf(data.entries(), data.shape(), data.neighbours(), filter(), data.complete()))
  const search = useSearch(data, text)
  const rows = createMemo(() => {
    const by = filter()
    const found = by ? search.found().filter((entry) => passes(entry, by)) : search.found()
    const { id, dir } = sort()
    // The worker's order is by key already, the greatest first.
    return id === KEY_COLUMN && dir === 'desc' ? found : sortRows(found, id, dir ?? 'asc')
  })
  // An order or a filter over part of the keys would say something false of the rest.
  createEffect(() => {
    if (filter() || sort().id !== KEY_COLUMN || sort().dir !== 'desc') data.all()
  })
  return {
    data,
    search,
    rows,
    table,
    text,
    type: setText,
    filter,
    setFilter: (next) => setFilter(() => next),
    sort,
    setSort,
  }
}

const filterText = (filter: Filter) => `${filter.field} is ${filter.label || 'empty'}`

export function TableView(props: { state: TableState; picked: string | null; pick: (key: string | null) => void }) {
  const { state } = props
  const { data } = state
  const wide = () => iii.env.windowClass === 'wide'
  const source = createList<Entry>({ key: 'key' })
  const [shown, setShown] = createSignal(PAGE)
  createEffect(() => {
    state.text()
    state.filter()
    state.sort()
    setShown(PAGE)
  })
  createEffect(() => source.set(state.rows().slice(0, shown())))
  const columns = createMemo(() => {
    const hidden = new Set(viewOf(data.scope).hidden)
    return state
      .table()
      .columns.filter((column) => !hidden.has(column.field) || column.grid.id === KEY_COLUMN)
      .map((column) => column.grid)
  })
  const toggle = (next: Filter | undefined) => {
    if (next) state.setFilter(sameFilter(next, state.filter()) ? null : next)
  }
  const onFilter = (id: string, value: JsonValue) => {
    const column = state.table().columns.find((c) => c.grid.id === id)
    toggle(column?.bars.find((bar) => bar.part.filter === value)?.filter)
  }
  const line = () => {
    const found = state.rows().length
    const read = data.entries().length
    const of = data.complete() ? plural(read, 'key') : `the first ${count(read)} of ${plural(data.total(), 'key')}`
    if (state.search.further()) return `${count(found)} found`
    // The page's subtitle says it already.
    if (found === read) return ''
    return `${count(found)} of ${of}`
  }
  const hiddenLine = () => {
    const { hidden } = state.table()
    return hidden ? `${plural(hidden, 'field')} more than the table takes. Open a key to see them all.` : ''
  }
  const compared = createMemo(() => {
    const entry = data.entries().find((e) => e.key === props.picked)
    return entry ? comparison(entry, data.entries(), data.neighbours(), state.table(), data.complete()) : null
  })
  return (
    <Row weight={1}>
      <Column weight={1}>
        <Show when={!wide()}>
          <Spread state={state} toggle={toggle} />
        </Show>
        <Row align="center" gap={8} padding={wide() ? [12, 16] : [8, 16]}>
          <TextField
            testTag="table-search"
            width={wide() ? 260 : undefined}
            weight={wide() ? 0 : 1}
            value={state.text()}
            placeholder="Key or value"
            leadingIcon="search"
            keyboard="search"
            clearable
            onChange={state.type}
          />
          <Show when={!wide()}>
            <Order state={state} />
          </Show>
          <Show when={wide()}>
            <Filtered state={state} />
            <Text testTag="table-line" role="small" tone="muted" weight={1} align="end">
              {line()}
            </Text>
          </Show>
        </Row>
        <Show when={!wide() && (state.filter() !== null || line() !== '')}>
          <Row align="center" gap={8} padding={[0, 16, 8, 16]} wrap>
            <Filtered state={state} />
            <Text testTag="table-line" role="small" tone="muted" visible={line() !== ''}>
              {line()}
            </Text>
          </Row>
        </Show>
        <DataGrid
          testTag="table"
          weight={1}
          source={source}
          columns={columns()}
          sort={state.sort()}
          selected={props.picked ?? undefined}
          onSort={(id) => state.setSort(nextSort(state.sort(), id))}
          onFilter={onFilter}
          onSelect={(key) => props.pick(props.picked === key && wide() ? null : String(key))}
          onEndReached={() => {
            if (shown() < state.rows().length) setShown((n) => n + PAGE)
            else data.more()
          }}
          empty={
            <Text testTag="table-none" role="small" tone="muted" align="center" padding={24}>
              {!state.search.asked() || state.search.sure() ? 'No key matches' : 'No key matches in what was searched'}
            </Text>
          }
          footer={
            <>
              <Text testTag="table-hidden" role="small" tone="muted" padding={16} visible={hiddenLine() !== ''}>
                {hiddenLine()}
              </Text>
              <Rest data={data} search={state.search} />
            </>
          }
        />
      </Column>
      <Named name={wide() ? props.picked : null}>
        {(name) => (
          <>
            <Divider vertical />
            <Column width={340}>
              <KeyPanel data={data} name={name} close={() => props.pick(null)} compared={compared()} />
            </Column>
          </>
        )}
      </Named>
    </Row>
  )
}

const nextSort = (now: GridSort, id: string): GridSort => ({
  id,
  dir: now.id === id && now.dir !== 'desc' ? 'desc' : 'asc',
})

/** The filter in force, as a chip that takes it off. */
function Filtered(props: { state: TableState }) {
  return (
    <Show when={props.state.filter()}>
      {(filter) => (
        <Chip testTag="filter" selected icon="x" onPress={() => props.state.setFilter(null)}>
          {filterText(filter())}
        </Chip>
      )}
    </Show>
  )
}

/** In a compact window the grid has no header: the first choice's spread filters. */
function Spread(props: { state: TableState; toggle: (filter: Filter | undefined) => void }) {
  const { state } = props
  const split = createMemo(() => state.table().columns.find((c) => c.grid.summary?.kind === 'split'))
  const parts = () => split()?.grid.summary?.parts ?? []
  return (
    <Show when={parts().length}>
      <Column padding={[12, 16, 0, 16]}>
        <Meter
          testTag="split"
          values={parts().map((part) => part.value)}
          labels={parts().map((part) => part.label)}
          hues={parts().map((part) => part.hue ?? 'none')}
          thickness={20}
          legend
          selected={split()?.grid.summary?.selected ?? undefined}
          onSelect={(i) => props.toggle(split()?.bars[i]?.filter)}
        />
      </Column>
    </Show>
  )
}

/** The two ways a column can be in order, in its own words. */
export function waysOf(grid: GridColumn<Entry>): readonly [string, string] {
  if (grid.id === KEY_COLUMN) return ['A to Z', 'Z to A']
  if (grid.type === 'time') return ['Oldest first', 'Newest first']
  if (grid.detail === 'list') return ['Fewest items first', 'Most items first']
  if (grid.type === 'number') return ['Lowest first', 'Highest first']
  if (grid.type === 'toggle') return ['No first', 'Yes first']
  return ['A to Z', 'Z to A']
}

/** In a compact window, beside the search: what the rows are in order of, and a menu to change it. */
function Order(props: { state: TableState }) {
  const { state } = props
  let anchor: NodeRef | undefined
  const current = () => state.table().columns.find((c) => c.grid.id === state.sort().id)
  const way = () => {
    const column = current()
    return column ? waysOf(column.grid)[state.sort().dir === 'desc' ? 1 : 0] : ''
  }
  const order = async () => {
    const columns = state.table().columns.filter((c) => c.grid.sortable !== false)
    const now = state.sort()
    const at = await iii.ui.actionMenu(anchor ?? null, {
      title: 'Order by',
      actions: columns.map((c) =>
        c.grid.id === now.id ? { label: c.grid.title, checked: true, hint: way() } : { label: c.grid.title },
      ),
    })
    if (at >= 0) state.setSort(nextSort(now, columns[at].grid.id))
  }
  return (
    <Button
      ref={(node) => (anchor = node)}
      testTag="order"
      kind="outline"
      icon={state.sort().dir === 'desc' ? 'arrow-down-wide-narrow' : 'arrow-up-narrow-wide'}
      a11yLabel={`Order by ${fieldOf(state.sort().id) ?? 'key'}, ${way().toLowerCase()}`}
      onPress={() => void order()}
    >
      {`By ${clip(fieldOf(state.sort().id) ?? 'key', 12)}`}
    </Button>
  )
}

/** Which fields are columns; kept on this device. */
export function ColumnsSheet(props: { state: TableState; open: boolean; close: () => void }) {
  const { data } = props.state
  const hidden = () => new Set(viewOf(data.scope).hidden)
  return (
    <Sheet open={props.open} title="Columns" onDismiss={props.close}>
      <Column gap={4} padding={16}>
        <For each={props.state.table().columns.flatMap((column) => (column.field ? [column.field] : []))}>
          {(field) => (
            <Checkbox
              testTag="column"
              checked={!hidden().has(field)}
              onChange={(on) => {
                const next = hidden()
                if (on) next.delete(field)
                else next.add(field)
                setView(data.scope, { hidden: [...next] })
              }}
            >
              {field || '(no name)'}
            </Checkbox>
          )}
        </For>
      </Column>
    </Sheet>
  )
}
