/** The pages of the data pieces: ValueView, Diff, DataGrid, Treemap, Flow. */
import {
  Button,
  Column,
  createList,
  createMemo,
  createSignal,
  DataGrid,
  Diff,
  EmptyState,
  Flow,
  type GridColumn,
  type GridSort,
  IconButton,
  iii,
  type JsonValue,
  Meter,
  Page,
  Row,
  Show,
  Text,
  Treemap,
  type TreemapItem,
  type ValueHint,
  type ValuePath,
  ValueView,
  withValueAt,
} from '@iii-dev/native-ui'
import { FLOW_COLUMNS, FLOW_LINKS, HOUR, noise, ORDER, type Order, order, SCOPES, STATUS_HUES, STATUSES } from './acme'
import { Section, Sheet, useNow } from './shared'

// ── ValueView ───────────────────────────────────────────────────────────────

const ORDER_HINTS: ValueHint[] = [
  {
    path: ['status'],
    options: STATUSES.map((value) => ({ value, hue: STATUS_HUES[value] })),
    note: `one of ${STATUSES.length}`,
  },
  { path: ['paid_at'], kind: 'time' },
  { path: ['created_at'], kind: 'time' },
  { path: ['coupon'], kind: 'text' },
  { path: ['items', null, 'price'], decimals: 2 },
]
const pathText = (path: ValuePath) => path.map((s, i) => (typeof s === 'number' ? `[${s}]` : i ? `.${s}` : s)).join('')

export function ValuePage() {
  const now = useNow()
  const saved = ORDER(now)
  const [draft, setDraft] = createSignal(saved)
  const [last, setLast] = createSignal('none')
  return (
    <Sheet title="ValueView" tag="vv" last={last()}>
      <Section title="TO READ">
        <ValueView testTag="vv-read" value={saved} hints={ORDER_HINTS} expanded={[['customer']]} />
      </Section>
      <Section title="TO EDIT, AGAINST WHAT IS SAVED">
        <ValueView
          testTag="vv-edit"
          value={draft()}
          base={saved}
          editable
          hints={ORDER_HINTS}
          expanded={[['items'], ['items', 0]]}
          onEdit={(path, value) => {
            setDraft((d) => withValueAt(d, path, value))
            setLast(`${pathText(path)} = ${JSON.stringify(value)}`)
          }}
        />
        <Diff testTag="vv-edit-diff" before={saved} after={draft()} />
        <Button testTag="vv-discard" kind="outline" onPress={() => setDraft(saved)}>
          Discard
        </Button>
      </Section>
      <Section title="FIELDS ADDED AND REMOVED SINCE">
        <ValueView
          testTag="vv-base"
          value={{ plan: 'team', seats: 12, trial: false }}
          base={{ plan: 'solo', seats: 12, promo: 'WINTER' }}
        />
      </Section>
      <Section title="DENSE, AS IN A CARD">
        <ValueView testTag="vv-dense" dense value={saved} hints={ORDER_HINTS} />
      </Section>
      <Section title="SCALARS, NULL, AN EMPTY OBJECT, AN EMPTY LIST, NOT SET">
        <ValueView testTag="vv-text" value="A value can be one text" />
        <ValueView testTag="vv-number" value={1e21} />
        <ValueView testTag="vv-toggle" value={false} />
        <ValueView testTag="vv-null" value={null} />
        <ValueView testTag="vv-object" value={{}} />
        <ValueView testTag="vv-list" value={[]} />
        <ValueView testTag="vv-unset" />
      </Section>
      <Section title="LONG: A TEXT, A LIST OF 250, A KEY WITH NO SPACES, SIX LEVELS">
        <ValueView
          testTag="vv-long"
          value={{
            notes: Array.from({ length: 12 }, (_, i) => `Line ${i + 1}: the customer called about the delivery.`).join(
              '\n',
            ),
            history: Array.from({ length: 250 }, (_, i) => ({ at: now - i * HOUR, by: 'orders-api', total: i })),
            'a-key-that-is-longer-than-the-column-of-the-names-and-has-no-space-to-break-at': 'x'.repeat(400),
            a: { b: { c: { d: { e: { f: 'six levels down' } } } } },
          }}
          expanded={[['history'], ['a'], ['a', 'b'], ['a', 'b', 'c'], ['a', 'b', 'c', 'd'], ['a', 'b', 'c', 'd', 'e']]}
        />
      </Section>
    </Sheet>
  )
}

// ── Diff ────────────────────────────────────────────────────────────────────

export function DiffPage() {
  const now = useNow()
  const before = ORDER(now)
  const after = [
    [['status'], 'shipped'],
    [['total'], 175.5],
    [['customer', 'address', 'floor'], 4],
    [['items', 0, 'qty'], 3],
    [['gift'], false],
  ].reduce<JsonValue>((v, [path, next]) => withValueAt(v, path as ValuePath, next as JsonValue), before)
  return (
    <Sheet title="Diff">
      <Section title="IN ONE LINE EACH, THE FIRST THREE">
        <Diff testTag="df-inline" before={before} after={after} />
      </Section>
      <Section title="AS A BLOCK, ALL OF THEM">
        <Diff testTag="df-block" before={before} after={after} kind="block" max={0} />
      </Section>
      <Section title="ONLY WHAT IS IN customer">
        <Diff testTag="df-path" before={before} after={after} path={['customer']} />
      </Section>
      <Section title="CREATED, DELETED, THE SAME">
        <Diff testTag="df-created" after={{ id: 'sess_84f2', user: 'ana' }} />
        <Diff testTag="df-deleted" before={{ id: 'sess_84f2', user: 'ana' }} kind="block" />
        <Diff testTag="df-same" before={before} after={ORDER(now)} />
      </Section>
      <Section title="A LIST: ONE TAKEN OUT OF THE MIDDLE, ONE ADDED AT THE END">
        <Diff testTag="df-list-out" before={['a', 'b', 'c', 'd']} after={['a', 'c', 'd']} />
        <Diff testTag="df-list-in" before={{ tags: ['new'] }} after={{ tags: ['new', 'vip'] }} />
      </Section>
      <Section title="ONLY THE TYPE, NULL, A LONG TEXT">
        <Diff testTag="df-type" before={{ rollout: 25 }} after={{ rollout: '25' }} />
        <Diff testTag="df-null" before={{ paid_at: null }} after={{ paid_at: now }} />
        <Diff
          testTag="df-long"
          before={{ message: `The delivery is late. ${'Sorry. '.repeat(40)}` }}
          after={{ message: `The delivery is on time. ${'Great. '.repeat(40)}` }}
        />
      </Section>
    </Sheet>
  )
}

// ── DataGrid ────────────────────────────────────────────────────────────────

const ALL = 500
const PAGE = 60
const city = (o: Order) => o.customer.city
const SORT_BY: Record<string, (o: Order) => string | number> = {
  key: (o) => Number(o.key.slice(6)),
  status: (o) => o.status,
  total: (o) => o.total,
  paid_at: (o) => o.paid_at ?? 0,
  updated_at: (o) => o.updated_at,
  items: (o) => o.items.length,
  city,
}
const BUCKETS = [0, 90, 180, 270, 360, 450, 540, 630]

export function GridPage() {
  const now = useNow()
  const all = Array.from({ length: ALL }, (_, i) => order(i, now))
  const rows = createList<Order>({ key: 'key' })
  const [sort, setSort] = createSignal<GridSort>({ id: 'updated_at', dir: 'desc' })
  const [status, setStatus] = createSignal<string | null>(null)
  const [total, setTotal] = createSignal<number | null>(null)
  const [shown, setShown] = createSignal(PAGE)
  const [none, setNone] = createSignal(false)
  const [picked, setPicked] = createSignal<string | number>()
  const found = createMemo(() => {
    const by = SORT_BY[sort().id]
    const sign = sort().dir === 'desc' ? -1 : 1
    return (none() ? [] : all)
      .filter((o) => status() === null || o.status === status())
      .filter((o) => total() === null || Math.floor(o.total / 90) === total())
      .sort((a, b) => (by(a) < by(b) ? -sign : by(a) > by(b) ? sign : 0))
  })
  const show = () => rows.set(found().slice(0, shown()))
  show()
  const filterBy = (column: string, value: JsonValue) => {
    if (column === 'status') setStatus((s) => (s === value ? null : String(value)))
    else setTotal((t) => (t === value ? null : Number(value)))
    setShown(PAGE)
    show()
  }
  const statuses = STATUSES.map((label) => ({
    label,
    value: all.filter((o) => o.status === label).length,
    hue: STATUS_HUES[label],
  }))
  const totals = BUCKETS.map((from, i) => ({
    label: `${from} to ${from + 90}`,
    value: all.filter((o) => Math.floor(o.total / 90) === i).length,
    filter: i,
  }))
  const statusAt = () => (STATUSES as readonly (string | null)[]).indexOf(status())
  const columns = createMemo((): GridColumn<Order>[] => [
    { id: 'key', title: 'Key', width: 140 },
    {
      id: 'status',
      title: 'status',
      detail: 'one of 4',
      type: 'choice',
      options: STATUSES.map((value) => ({ value, hue: STATUS_HUES[value] })),
      summary: { kind: 'split', parts: statuses, selected: statusAt() },
    },
    {
      id: 'total',
      title: 'total',
      detail: 'number',
      decimals: 2,
      summary: { kind: 'bars', hue: 'blue', parts: totals, selected: total() },
    },
    { id: 'paid_at', title: 'paid_at', detail: 'time', type: 'time', empty: 'not yet' },
    { id: 'gift', title: 'gift', sortable: false },
    { id: 'city', title: 'customer.city', value: city, summary: { kind: 'text', text: '6 different' } },
    { id: 'items', title: 'items', detail: 'list' },
    { id: 'customer', title: 'customer', width: 220, sortable: false },
    { id: 'note', title: 'note', sortable: false },
    { id: 'updated_at', title: 'updated_at', type: 'time' },
  ])
  return (
    <Page
      title="DataGrid"
      subtitle={`${found().length} of ${ALL}`}
      actions={
        <IconButton
          testTag="dg-none"
          icon="list-filter"
          label="A filter that finds nothing"
          active={none()}
          onPress={() => {
            setNone((v) => !v)
            show()
          }}
        />
      }
    >
      <Show when={iii.env.windowClass === 'compact'}>
        <Column padding={16}>
          <Meter
            testTag="dg-filter"
            values={statuses.map((s) => s.value)}
            labels={[...STATUSES]}
            hues={statuses.map((s) => s.hue)}
            legend
            selected={statusAt()}
            onSelect={(i) => filterBy('status', STATUSES[i])}
          />
        </Column>
      </Show>
      <DataGrid
        testTag="dg-orders"
        weight={1}
        source={rows}
        columns={columns()}
        sort={sort()}
        selected={picked()}
        onSort={(id) => {
          setSort((s) => ({ id, dir: s.id === id && s.dir === 'asc' ? 'desc' : 'asc' }))
          show()
        }}
        onFilter={filterBy}
        onSelect={(key) => setPicked((k) => (k === key ? undefined : key))}
        onEndReached={() => {
          if (shown() >= found().length) return
          setShown((n) => n + PAGE)
          show()
        }}
        empty={
          <EmptyState testTag="dg-empty" icon="search" title="No orders" description="Take a filter off to see them." />
        }
        footer={
          <Text testTag="dg-count" role="small" tone="muted" padding={16}>
            {`${rows.items().length} of ${found().length} loaded, ${picked() ?? 'none'} picked`}
          </Text>
        }
      />
    </Page>
  )
}

// ── Treemap ─────────────────────────────────────────────────────────────────

export function TreemapPage() {
  const [inside, setInside] = createSignal<TreemapItem>()
  const [tile, setTile] = createSignal<string>()
  const keys = (): TreemapItem[] =>
    Array.from({ length: 24 }, (_, i) => ({
      id: `${inside()?.id}/${i}`,
      label: `${inside()?.id}_${1042 - i}`,
      detail: `${(8 * 0.82 ** i).toFixed(1)} KB`,
      value: 8000 * 0.82 ** i,
      heat: noise(i),
    }))
  return (
    <Sheet title="Treemap" tag="tm" last={`${inside()?.id ?? 'all'} ${tile() ?? 'none'}`}>
      <Section title="SPACE BY SCOPE: A TAP SELECTS, ANOTHER GOES INSIDE">
        <Treemap
          testTag="tm-scopes"
          height={280}
          hue="blue"
          items={inside() ? keys() : SCOPES}
          selected={tile()}
          onSelect={setTile}
          onOpen={(id) => {
            if (inside()) return
            setInside(SCOPES.find((s) => s.id === id))
            setTile(undefined)
          }}
        />
        <Button testTag="tm-back" kind="outline" enabled={inside() !== undefined} onPress={() => setInside(undefined)}>
          All scopes
        </Button>
      </Section>
      <Section title="MORE THAN THE LIMIT, MOST TOO SMALL FOR A LABEL">
        <Treemap
          testTag="tm-many"
          height={200}
          hue="purple"
          items={Array.from({ length: 240 }, (_, i) => ({ id: `k${i}`, label: `key-${i}`, value: 1000 / (i + 1) }))}
        />
      </Section>
      <Section title="ONE, NONE">
        <Treemap testTag="tm-one" height={80} items={[{ id: 'only', label: 'The only one', value: 1, heat: 0 }]} />
        <Treemap testTag="tm-empty" height={80} items={[]} />
      </Section>
    </Sheet>
  )
}

// ── Flow ────────────────────────────────────────────────────────────────────

export function FlowPage() {
  const [node, setNode] = createSignal<string | null>('s:orders')
  return (
    <Sheet title="Flow" tag="fl" last={node() ?? 'none'}>
      <Section title="WHO WRITES, WHERE, WHO LISTENS">
        <Flow
          testTag="fl-state"
          titles={['Who writes', 'Scopes', 'Who listens']}
          columns={FLOW_COLUMNS}
          links={FLOW_LINKS}
          selected={node()}
          onSelect={setNode}
        />
        <Row>
          <Button testTag="fl-clear" kind="ghost" onPress={() => setNode(null)}>
            Show all
          </Button>
        </Row>
      </Section>
      <Section title="TWO COLUMNS, NAMES THAT DON'T FIT">
        <Flow
          testTag="fl-two"
          columns={[
            [
              {
                id: 'a',
                label: 'the-importer-of-the-marketplace-orders',
                detail: 'every 5 minutes, from three regions',
              },
              { id: 'b', label: 'cron' },
            ],
            [{ id: 'c', label: 'orders-of-the-marketplace-in-latin-america' }],
          ]}
          links={[
            { from: 'a', to: 'c', value: 900, hue: 'purple' },
            { from: 'b', to: 'c', value: 1 },
          ]}
        />
      </Section>
      <Section title="NODES WITH NO LINKS, THEN NOTHING">
        <Flow testTag="fl-no-links" columns={FLOW_COLUMNS.slice(0, 2)} links={[]} />
        <Flow testTag="fl-empty" columns={[]} links={[]} />
      </Section>
    </Sheet>
  )
}
