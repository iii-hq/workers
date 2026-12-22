/**
 * All it knows, in a wide window (M17): the places and the kinds worth a
 * look, the memories as a table, and the one picked beside them. An answer
 * takes you to the next.
 */

import {
  Button,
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
  iii,
  type JsonValue,
  ListRow,
  Markdown,
  Row,
  Scroll,
  Show,
  StatusDot,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import { bringBack, forget, right } from '../actions'
import { useHand, useKept, useShown } from '../hand'
import { useLooked } from '../looking'
import { keyOf, type Memory } from '../model/api'
import { finder } from '../model/find'
import { fits, LOOKS, rowOf, type Sort, type SweepRow, sorted, turned } from '../model/sweep'
import { clockTime, count, midnight } from '../model/time'
import { dayTime, ends, heard, subject } from '../model/words'
import {
  clock,
  countOf,
  learntOn,
  mark,
  memories,
  memory,
  moment,
  perBank,
  place,
  places,
  ready,
  rulesOf,
  stillGone,
  those,
  unread,
  useGone,
  useJournal,
  whereabouts,
} from '../store'
import { useQuestions } from '../tidying'
import { Busy, Heading, Open, once, openPage, Unread, useOpened } from '../ui'
import { AlsoAbout, How, UsedToSay } from './memory'

const [show, setShow] = createSignal('all')
const [query, setQuery] = createSignal('')
const [sort, setSort] = createSignal<Sort>({ id: 'last', dir: 'desc' })
/** Only the ones said this many times. */
const [times, setTimes] = createSignal<number | null>(null)
/** The one beside the table; '': the first one there is, once there is one. */
const [picked, setPicked] = createSignal('')
/** Changes with each pick of the person's: an answer that goes on to the next one is none. */
const [picks, setPicks] = createSignal(0)
const pick = (key: string): void => {
  setPicks((n) => n + 1)
  setPicked(key)
}

export { query, setQuery }

const look = (to: string): void => {
  setShow(to)
  setTimes(null)
  pick('')
}

/** Shows one memory here, wherever it is asked from. */
export function reveal(m: Memory): void {
  if (!fits(m, untrack(show), moment(), learntOn(m))) look('all')
  setQuery('')
  setTimes(null)
  pick(m.key)
}

/** Rows the table gets at once. */
const ROWS = 100
/** Six and more are one bar. */
const OFTEN = 6
const roomy = (): boolean => iii.env.width === 0 || iii.env.width >= 1180
const PANE = 372
/** Of the columns, by their id. */
const WIDTHS = { text: 300, where: 128, said: 88, last: 92, told: 116 }
// Outside the component: a new function makes the grid go over every row again.
const quiet = () => 'muted' as const
const endsSoon = (row: SweepRow) => (row.ends ? 'attention' : 'muted')
/** What the table has for a row's words in a window that has no room for all of its columns; null: it has. */
const cramped = (): number | null => {
  const { text, where, said, last, told } = WIDTHS
  const room = iii.env.width - PANE - where - said - last - 1
  return roomy() || room > text + told ? null : Math.min(text, room - 1)
}

/** The rows, the one picked among them, and the way to the next one. */
export function useSweep() {
  const gone = useGone(() => (show() === 'gone' ? places().map((p) => p.bank) : []))
  const looked = useLooked(
    query,
    createMemo(() => {
      const look = show()
      return look === 'gone'
        ? stillGone(gone.all() ?? [])
        : those(memories(), (m, at, learnt) => fits(m, look, at, learnt))
    }),
  )
  /** The words that the rows were looked for with. */
  const q = createMemo(() => looked().q)
  const finds = createMemo(() => finder(q()))
  const base = createMemo(() => looked().among.filter(finds()))
  const rows = createMemo(() => {
    const n = times()
    return sorted(n === null ? base() : base().filter((m) => Math.min(m.said, OFTEN) === n), places(), sort())
  })
  /** Where it is in the table; -1: it left, and the pane says how. */
  const at = createMemo(() => {
    const now = whereabouts(picked())
    return rows().findIndex((m) => m.key === now)
  })
  const kept = useKept(picked)
  const one = createMemo(() => rows()[at()] ?? kept())
  const shown = useShown(() => (one() ? [one() as Memory] : []))
  const steady = useHand(() => one() && mark(one() as Memory), picks)
  let begun = false
  createEffect(() => {
    if (!rows().length) return
    if (!picked() || (!begun && untrack(at) < 0)) setPicked(rows()[0].key)
    begun = true
  })
  // Other rows, as the person asked for: one that is not among them is not what they look at.
  createEffect((before: readonly unknown[] | undefined) => {
    const asked = [show(), q(), times()]
    if (before?.some((x, i) => x !== asked[i]) && untrack(at) < 0) pick('')
    return asked
  }, undefined)
  /** The order there was when it was picked: an answer moves the row, not the reader. */
  let order: readonly string[] = []
  createEffect(() => {
    if (!ready()) return
    for (const what of [picked, show, q, sort, times, gone.all]) what()
    const now = untrack(rows).map((m) => m.key)
    // One that left is still where it was.
    if (!untrack(picked) || now.includes(untrack(picked))) order = now
  })
  /** The nearest there is after, or before, where one was. */
  const beside = (key: string, by: number): string | undefined => {
    const i = order.indexOf(key)
    const way = by > 0 ? order.slice(i + 1) : order.slice(0, Math.max(0, i)).reverse()
    return way.find((key) => rows().some((m) => m.key === key))
  }
  const opened = useOpened('', (m) => {
    opened.leave()
    setPicked(beside(m.key, 1) ?? beside(m.key, -1) ?? '')
  })
  const step = (by: number) => {
    const next = at() < 0 ? beside(picked(), by) : rows()[at() + by]?.key
    if (!next) return
    opened.leave()
    pick(next)
  }
  /** What the table says with no rows. */
  const none = () => {
    if (show() === 'gone' && gone.error()) return `Couldn’t read them: ${gone.error()}`
    if (show() === 'gone' && !gone.all()) return 'Reading…'
    return q() ? `Nothing about “${q()}”.` : 'Nothing it knows fits that.'
  }
  const beyond = () => (show() === 'gone' ? gone.beyond() : unread())
  return { base, rows, at, one, shown, steady, opened, step, none, beyond }
}
export type Sweeping = ReturnType<typeof useSweep>

export const SHORTCUTS = [
  { id: 'next', keys: 'j', label: 'Next memory' },
  { id: 'before', keys: 'k', label: 'Memory before' },
  { id: 'right', keys: 'y', label: 'That’s right' },
  { id: 'change', keys: 'e', label: 'Change its words' },
  { id: 'forget', keys: 'delete', label: 'Forget it' },
]

export async function shortcut(id: string, sweep: Sweeping): Promise<void> {
  const m = sweep.one()
  if (id === 'next') return sweep.step(1)
  if (id === 'before') return sweep.step(-1)
  if (!m || m.gone !== null || !iii.env.online || sweep.shown.news() || !sweep.steady()) return
  if (id === 'change') return sweep.opened.edit(m)
  if (sweep.opened.editing()) return
  await once(mark(m), async () => {
    if (await (id === 'right' ? right(m) : forget(m))) sweep.opened.settled(m, id === 'right')
  })
}

export function Sweep(props: { sweep: Sweeping }) {
  useJournal()
  return (
    <Row weight={1}>
      <Show when={roomy()}>
        <Side />
        <Divider vertical />
      </Show>
      <Column weight={1}>
        <Show when={!roomy()}>
          <Scroll axis="horizontal" gap={8} padding={[10, 16]} testTag="chips">
            <For each={side()}>
              {(s) => (
                <Chip testTag={`show:${s.id}`} hue={s.hue} selected={show() === s.id} onPress={() => look(s.id)}>
                  {`${s.text}  ${s.n ?? ''}`.trim()}
                </Chip>
              )}
            </For>
          </Scroll>
          <Divider />
        </Show>
        <Table sweep={props.sweep} />
      </Column>
      <Divider vertical />
      <Pane sweep={props.sweep} />
    </Row>
  )
}

/** How many a row of the side has; null: it is read when it is opened. */
const side = () => [
  { id: 'all', text: 'Everything', n: (memories().length + unread()) as number | null, hue: 'none' as const, group: 0 },
  ...places().map((p) => ({
    id: p.bank,
    text: p.name,
    n: countOf(p.bank),
    hue: p.hue,
    group: 0,
  })),
  ...LOOKS.map((l) => ({
    id: l.id as string,
    text: l.text,
    n: l.id === 'gone' ? null : those(memories(), (m, at, learnt) => fits(m, l.id, at, learnt)).length,
    hue: 'none' as const,
    group: 1,
  })),
]

function Side() {
  const { count: asked } = useQuestions()
  const all = createMemo(side)
  const row = (id: string) => all().find((s) => s.id === id)
  const ids = (group: number) => createMemo(() => all().flatMap((s) => (s.group === group ? [s.id] : [])))
  const line = (id: string) => (
    <ListRow
      testTag={`show:${id}`}
      title={row(id)?.text ?? ''}
      hue={row(id)?.hue}
      selected={show() === id}
      onPress={() => look(id)}
      trailing={
        <Text role="small" tone="muted">
          {row(id)?.n === null ? '' : String(row(id)?.n ?? '')}
        </Text>
      }
    />
  )
  const rules = () => places().flatMap((p) => (show() === p.bank || show() === 'all' ? [...rulesOf(p.bank)] : []))
  return (
    <Scroll width={216} padding={[16, 0]} testTag="side">
      <Column padding={[0, 16, 6, 16]}>
        <Heading text="Where it is told" />
      </Column>
      <For each={ids(0)()}>{line}</For>
      <Column padding={[18, 16, 6, 16]}>
        <Heading text="To look at" />
      </Column>
      <ListRow
        testTag="questions"
        visible={asked() > 0}
        title="Questions"
        onPress={() => void iii.nav.push('tidy')}
        trailing={
          <Text role="small" tone="warning">
            {String(asked())}
          </Text>
        }
      />
      <For each={ids(1)()}>{line}</For>
      <Column gap={6} padding={[18, 16, 0, 16]} visible={rules().length > 0}>
        <Heading text="Rules, in every chat" />
        <For each={rules()}>{(rule) => <Markdown dense text={rule} />}</For>
      </Column>
    </Scroll>
  )
}

function Table(props: { sweep: Sweeping }) {
  const { sweep } = props
  const source = createList<SweepRow>({ key: 'key' })
  /** How many rows it holds: more come as they are reached, and the one picked is always among them. */
  const [most, setMost] = createSignal(ROWS)
  createEffect(() => {
    for (const what of [show, query, sort, times]) what()
    setMost(ROWS)
  })
  const held = createMemo(() => Math.max(most(), Math.ceil((sweep.at() + 30) / ROWS) * ROWS))
  createEffect(() => {
    const at = moment()
    const rows = sweep.rows().slice(0, held())
    source.set(rows.map((m) => rowOf(m, at, (ms) => clockTime(at.clock, ms))))
  })
  const gone = () => show() === 'gone'
  const today = (at: (m: Memory) => number) => {
    const start = midnight(clock(), moment().now)
    return sweep.base().filter((m) => at(m) >= start).length
  }
  const columns = createMemo((): GridColumn<SweepRow>[] => {
    const base = sweep.base()
    const per = perBank(base)
    const here = places().map((p) => ({ p, n: per.get(p.bank) ?? 0 }))
    const at = moment()
    const ending = base.filter((m) => fits(m, 'ending', at, 0)).length
    const less = cramped()
    const all: GridColumn<SweepRow>[] = [
      {
        id: 'text',
        title: gone()
          ? `${count(sweep.rows().length, 'one', 'ones')} not told`
          : count(sweep.rows().length, 'memory', 'memories'),
        width: less ?? WIDTHS.text,
        sortable: false,
        summary: {
          kind: 'text',
          text: gone() ? 'Kept, in case you want one back' : `${today(learntOn)} new today`,
        },
      },
      {
        id: 'where',
        title: 'Where',
        type: 'choice',
        width: WIDTHS.where,
        options: places().map((p) => ({ value: p.bank, label: p.name, hue: p.hue })),
        summary: {
          kind: 'split',
          parts: here.filter((x) => x.n).map((x) => ({ value: x.n, label: x.p.name, hue: x.p.hue, filter: x.p.bank })),
          selected: null,
        },
      },
      {
        id: 'said',
        title: 'Said',
        type: 'number',
        width: WIDTHS.said,
        empty: ' ',
        ...(gone()
          ? {}
          : {
              summary: {
                kind: 'bars' as const,
                parts: Array.from({ length: OFTEN }, (_, i) => ({
                  value: base.filter((m) => Math.min(m.said, OFTEN) === i + 1).length,
                  label: `${i + 1}${i + 1 === OFTEN ? ' or more' : ''}`,
                  filter: i + 1,
                })),
                selected: times() === null ? null : (times() ?? 1) - 1,
              },
            }),
      },
      {
        id: 'last',
        title: gone() ? 'Gone' : 'Last',
        width: WIDTHS.last,
        tone: quiet,
        summary: { kind: 'text', text: `${today((m) => m.gone ?? m.last)} today` },
      },
      {
        id: 'told',
        title: 'Told',
        width: WIDTHS.told,
        sortable: !gone(),
        tone: endsSoon,
        ...(gone() ? {} : { summary: { kind: 'text' as const, text: `${ending} run${ending === 1 ? 's' : ''} out` } }),
      },
    ]
    // How it is told is in the pane too, in a sentence.
    return less === null ? all : all.slice(0, -1)
  })
  const onFilter = (id: string, value: JsonValue) => {
    if (id === 'where') {
      if (show() === value) look('all')
      else look(String(value))
    }
    if (id === 'said') setTimes((n) => (n === value ? null : Number(value)))
  }
  return (
    <DataGrid
      testTag="table"
      weight={1}
      source={source}
      columns={columns()}
      sort={{ ...sort() }}
      selected={sweep.rows()[sweep.at()]?.key}
      onSort={(id: string) => setSort((now) => turned(now, id))}
      onFilter={onFilter}
      onEndReached={() => setMost((n) => (n < sweep.rows().length ? n + ROWS : n))}
      onSelect={(key: string | number) => {
        sweep.opened.leave()
        pick(String(key))
      }}
      footer={<Unread count={sweep.beyond()} />}
      empty={
        <Text testTag="table-none" tone="muted" align="center" padding={24}>
          {sweep.none()}
        </Text>
      }
    />
  )
}

/** The one picked: all there is to say of it, and what to do with it. */
function Pane(props: { sweep: Sweeping }) {
  const { sweep } = props
  const m = sweep.one
  return (
    <Scroll width={PANE} testTag="pane">
      <Show when={m()}>
        {(m) => (
          <>
            <Column gap={8} padding={[18, 16, 0, 16]}>
              <Row gap={8} align="center">
                <StatusDot hue={place(m().bank).hue} />
                <Text testTag="pane-where" role="small" tone="muted" weight={1} maxLines={1}>
                  {[place(m().bank).name, subject(m())].filter(Boolean).join(' · ')}
                </Text>
                <Text testTag="pane-at" role="codeSmall" tone="muted">
                  {sweep.at() < 0 ? '' : `${sweep.at() + 1} of ${sweep.rows().length}`}
                </Text>
              </Row>
              <Text testTag="pane-text" role="title" selectable tone={m().gone === null ? 'default' : 'muted'}>
                {m().text}
              </Text>
              <Show when={m().gone === null} fallback={<Gone memory={m()} />}>
                <Text testTag="pane-meta" role="small" tone="muted">
                  {[heard(m(), moment()), ends(m().until, moment())].filter(Boolean).join(', ')}
                </Text>
              </Show>
            </Column>
            <Show when={m().gone === null}>
              <Here memory={m()} sweep={sweep} />
            </Show>
            <Column height={20} />
          </>
        )}
      </Show>
    </Scroll>
  )
}

function Here(props: { memory: Memory; sweep: Sweeping }) {
  const m = () => props.memory
  const { opened, shown } = props.sweep
  return (
    <>
      <Column padding={[14, 16, 0, 16]}>
        <Divider />
        <Column padding={[8, 0, 0, 0]}>
          <Open memory={m()} opened={opened} shown={shown} all={() => openPage(m())} />
        </Column>
      </Column>
      <How memory={m()} shown={shown} />
      <UsedToSay memory={m()} />
      <AlsoAbout memory={m()} onPick={reveal} />
    </>
  )
}

function Gone(props: { memory: Memory }) {
  const m = () => props.memory
  const now = () => (m().into ? memory(keyOf(m().bank, m().into ?? '')) : null)
  const line = () => {
    const when = dayTime(moment(), m().gone ?? 0)
    if (!m().into) return `Forgotten ${when}. Kept on disk, told to nobody.`
    const by = now()
    return `Replaced ${when}${by ? ` by “${by.text}”` : ''}.`
  }
  return (
    <Column gap={12}>
      <Text testTag="pane-meta" role="small" tone="muted">
        {line()}
      </Text>
      <Row>
        <Busy testTag="pane-back" kind="outline" visible={!m().into} about={mark(m())} act={() => bringBack(m())}>
          Bring back
        </Busy>
        <Button
          testTag="pane-now"
          kind="outline"
          small
          visible={now() !== null}
          onPress={() => reveal(now() as Memory)}
        >
          See what it says now
        </Button>
      </Row>
    </Column>
  )
}
