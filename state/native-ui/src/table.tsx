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
import { count, plural } from './format'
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
  const [sort, setSort] = createSignal<GridSort>({ id: KEY_COLUMN, dir: 'asc' })
  const table = createMemo(() => tableOf(data.entries(), data.shape(), data.neighbours(), filter(), data.complete()))
  const search = useSearch(data, text)
  const rows = createMemo(() => {
    const by = filter()
    const found = by ? search.found().filter((entry) => passes(entry, by)) : search.found()
    const { id, dir } = sort()
    // The worker's order is by key already.
    return id === KEY_COLUMN && dir !== 'desc' ? found : sortRows(found, id, dir ?? 'asc')
  })
  // An order or a filter over part of the keys would say something false of the rest.
  createEffect(() => {
    if (filter() || sort().id !== KEY_COLUMN || sort().dir === 'desc') data.all()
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
    return found === read ? (data.complete() ? of : `The${of.slice(3)}`) : `${count(found)} of ${of}`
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
          <CompactFilters state={state} toggle={toggle} />
        </Show>
        <Row align="center" gap={8} padding={[12, 16]} wrap={!wide()}>
          <TextField
            testTag="table-search"
            width={wide() ? 260 : -1}
            value={state.text()}
            placeholder="Key or value"
            leadingIcon="search"
            keyboard="search"
            clearable
            onChange={state.type}
          />
          <Show when={state.filter()}>
            {(filter) => (
              <Chip testTag="filter" selected icon="x" onPress={() => state.setFilter(null)}>
                {filterText(filter())}
              </Chip>
            )}
          </Show>
          <Text testTag="table-line" role="small" tone="muted" weight={wide() ? 1 : 0} align={wide() ? 'end' : 'start'}>
            {line()}
          </Text>
        </Row>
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

/** In a compact window the grid has no header: the first choice's spread filters, and a menu orders. */
function CompactFilters(props: { state: TableState; toggle: (filter: Filter | undefined) => void }) {
  const { state } = props
  const split = createMemo(() => state.table().columns.find((c) => c.grid.summary?.kind === 'split'))
  const parts = () => split()?.grid.summary?.parts ?? []
  let anchor: NodeRef | undefined
  const order = async () => {
    const columns = state.table().columns.filter((c) => c.grid.sortable !== false)
    const now = state.sort()
    const at = await iii.ui.actionMenu(anchor ?? null, {
      title: 'Order by',
      actions: columns.map((c) => ({
        label: c.grid.title,
        checked: c.grid.id === now.id,
        ...(c.grid.id === now.id ? { hint: now.dir === 'desc' ? 'last first' : 'first first' } : {}),
      })),
    })
    if (at >= 0) state.setSort(nextSort(now, columns[at].grid.id))
  }
  const ordered = () => {
    const { id, dir } = state.sort()
    return `By ${fieldOf(id) ?? 'key'}${dir === 'desc' ? ', last first' : ''}`
  }
  return (
    <Column gap={12} padding={[12, 16, 0, 16]}>
      <Show when={parts().length}>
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
      </Show>
      <Row>
        <Button
          ref={(node) => (anchor = node)}
          testTag="order"
          small
          kind="outline"
          icon="arrow-up-down"
          onPress={() => void order()}
        >
          {ordered()}
        </Button>
      </Row>
    </Column>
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
