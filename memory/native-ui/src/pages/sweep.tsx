/**
 * All it knows, in a wide window (M17): the places and the kinds worth a
 * look, the memories as a table, and the one picked beside them. An answer
 * takes you to the next.
 */

import {
  Button,
  batch,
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
  onCleanup,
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
import { fitting, LOOKS, OFTEN, rowOf, type Sort, type SweepRow, sorted, summed, tallied, turned } from '../model/sweep'
import { clockTime, count, midnight } from '../model/time'
import { dayTime, ends, heard, type Moment, subject } from '../model/words'
import { everyStep, useLate } from '../slices'
import {
  became,
  countOf,
  elsewhere,
  learning,
  learntOn,
  mark,
  memories,
  memory,
  moment,
  place,
  places,
  ready,
  recent,
  rulesOf,
  unread,
  useGone,
  useJournal,
} from '../store'
import { useQuestions } from '../tidying'
import { Busy, Heading, Open, once, openPage, Rewording, Unread, useOpened } from '../ui'
import { isIt, saysTheSame, stillGone, under, type Who, whatIs, whoOf } from '../who'
import { begin, isWriting, NOT_SAVED, unsaved } from '../writing'
import { AlsoAbout, How, UsedToSay } from './memory'
import { Goings } from './where'

const [show, setShow] = createSignal('all')
const [query, setQuery] = createSignal('')
const [sort, setSort] = createSignal<Sort>({ id: 'last', dir: 'desc' })
/** Only the ones said this many times, while the column that says so is there. */
const [often, setTimes] = createSignal<number | null>(null)
const times = (): number | null => (often() !== null && laid().ids.includes('said') ? often() : null)
/** The one beside the table; '': the first one there is, once there is one. */
const [picked, setPicked] = createSignal<Who>('')
/** Changes with each pick of the person's, an answer that goes on to the next one included. */
const [picks, setPicks] = createSignal(0)
const pick = (m: Memory | undefined): void => {
  batch(() => {
    setPicks((n) => n + 1)
    setPicked(m ? whoOf(m) : '')
  })
}

export { query, setQuery }

const turn = (to: string): void => {
  setShow(to)
  setTimes(null)
}

/** Rows the table gets at once. */
const ROWS = 100
const roomy = (): boolean => iii.env.width === 0 || iii.env.width >= 1180
const SIDE = 216
const PANE = 372
/**
 * Of the columns, by their id: each has room for its longest words (`not told any more`, `28 Nov 2025`) and for its
 * title with the arrow of the order. test/widths.ts measures them.
 */
const WIDTHS = { text: 300, where: 128, said: 88, last: 114, told: 142 }
type Id = keyof typeof WIDTHS
/** What a row's words are left with before another column goes: the head of theirs, whole. */
const LEAST = 212
// Outside the component: a new function makes the grid go over every row again.
const quiet = (row: SweepRow) => (row.unsaved ? null : 'muted')
const endsSoon = (row: SweepRow) => (row.ends ? 'attention' : 'muted')
/** That words of it are not saved is said in the place of when, or, in a table with no room for that, of how it is told. */
const whenCell = (row: SweepRow) => (row.unsaved ? NOT_SAVED : row.last)
const howCell = (row: SweepRow) => (row.unsaved ? NOT_SAVED : row.told)
const howTone = (row: SweepRow) => (row.unsaved ? null : endsSoon(row))
/**
 * The columns the table has room for beside the pane, and what is left for a row's words, which end in “…” anyway. How
 * often it was said goes first, then when: the pane says both in a sentence, and the rows are in the order of the last.
 */
const laid = (): { ids: Id[]; text: number } => {
  const { width } = iii.env
  let ids = Object.keys(WIDTHS) as Id[]
  if (!width) return { ids, text: WIDTHS.text }
  // One less: the width is told without its fraction, and a column past the edge makes the table scroll sideways.
  const room = width - PANE - 1 - (roomy() ? SIDE + 1 : 0) - 1
  const left = () => ids.reduce((n, id) => (id === 'text' ? n : n - WIDTHS[id]), room)
  for (const id of ['said', 'last']) if (left() < LEAST) ids = ids.filter((other) => other !== id)
  return { ids, text: Math.min(WIDTHS.text, left()) }
}

/** The rows, the one picked among them, and the way to the next one. */
export function useSweep() {
  const gone = useGone(() => (show() === 'gone' ? places().map((p) => p.bank) : []))
  const looked = useLooked(
    query,
    createMemo(() => {
      const look = show()
      if (look === 'gone') return stillGone(gone.all() ?? [])
      if (look === 'all') return recent()
      const [is, learnt] = [fitting(look, moment()), look === 'new' ? learning() : null]
      return recent().filter((m) => is(m, learnt?.get(m.key) ?? 0))
    }),
  )
  /** The words that the rows were looked for with. */
  const q = createMemo(() => looked().q)
  const base = createMemo(() => looked().found)
  const rows = createMemo(() => {
    const n = times()
    return sorted(n === null ? base() : base().filter((m) => Math.min(m.said, OFTEN) === n), places(), sort())
  })
  /** Where it is in the table; -1: it left, and the pane says how. */
  const at = createMemo(() => {
    const now = whatIs(picked())
    return rows().findIndex((m) => m.key === now?.key)
  })
  const kept = useKept(picked)
  const one = createMemo(() => rows()[at()] ?? kept())
  const writing = () => isWriting(one())
  const shown = useShown(() => (one() ? [one() as Memory] : []))
  const steady = useHand(() => one() && mark(one() as Memory), picks)
  let begun = false
  // The first there is, when none is picked or a page opens on one that is not there, unless its words are being changed.
  createEffect(() => {
    if (!rows().length) return
    if (!picked() || (!begun && untrack(at) < 0 && !untrack(writing))) setPicked(whoOf(rows()[0]))
    begun = true
  })
  // Other rows, as the person asked for: one that is not among them is not what they look at, unless its words are being
  // changed: what was written stays with its memory, whatever the table shows. A page that is turned brings a filter back.
  createEffect((before: readonly unknown[] | undefined) => {
    const asked = [show(), q(), times()]
    if (before?.some((x, i) => x !== asked[i]) && untrack(at) < 0 && !untrack(writing)) pick(undefined)
    return asked
  }, undefined)
  /** The rows there were with the last one picked among them, and where it was: an answer moves the row, not the reader. */
  let [order, spot]: [readonly Memory[], number] = [[], -1]
  createEffect((before: readonly unknown[] | undefined) => {
    if (!ready()) return
    const asked = [picked(), show(), q(), sort(), times(), gone.all()]
    if (before?.every((x, i) => x === asked[i])) return asked
    const [now, here] = [untrack(rows), untrack(at)]
    const among = new Set(now.map((m) => m.key))
    // One that left is still where it was, unless none of these was there with it.
    if (!untrack(picked) || here >= 0 || !order.some((m) => among.has(m.key))) [order, spot] = [now, here]
    return asked
  }, undefined)
  /** What one of those is now: it can have other words since, or be in another place. */
  const since = (m: Memory): Memory | null => {
    const now = memory(m.key) ?? under(m.key)
    return now?.first === m.first ? became(now) : null
  }
  /** The nearest there is after, or before, where one was. */
  const beside = (i: number, by: number): Memory | undefined => {
    const way = by > 0 ? order.slice(i + 1) : order.slice(0, Math.max(0, i)).reverse()
    const among = new Map(rows().map((m) => [m.key, m]))
    // Rows that came late, by a search, have none that was there with it: the next one is the first of them.
    if (by > 0 && !order.some((m) => among.has(m.key))) return rows()[0]
    for (const was of way) {
      const there = among.get(was.key)
      const m = there?.first === was.first ? there : since(was)
      if (m && among.has(m.key)) return m
    }
    return undefined
  }
  const opened = useOpened((m) => {
    // Answered late, with another one picked by now: that one stays.
    if (isIt(picked(), m)) pick(beside(spot, 1) ?? beside(spot, -1))
  })
  /** A place or a kind: the first there is, or, with its words being changed, the one there was. */
  const look = (to: string) => {
    turn(to)
    if (!writing()) pick(undefined)
  }
  /** Shows one memory here, wherever it is asked from. */
  const reveal = (m: Memory) => {
    if (!fitting(show(), moment())(m, learntOn(m))) turn('all')
    setQuery('')
    setTimes(null)
    pick(m)
  }
  const step = (by: number) => {
    const next = at() < 0 ? beside(spot, by) : rows()[at() + by]
    if (next) pick(next)
  }
  /** What the table says with no rows. */
  const none = () => {
    if (show() === 'gone' && gone.error()) return `Couldn’t read them: ${gone.error()}`
    if (show() === 'gone' && !gone.all()) return 'Reading…'
    if (!looked().done) return 'Looking…'
    return q() ? `Nothing about “${q()}”.` : 'Nothing it knows fits that.'
  }
  const beyond = () => (show() === 'gone' ? gone.beyond() : unread())
  return { q, base, rows, done: () => looked().done, at, one, shown, steady, opened, look, reveal, step, none, beyond }
}
export type Sweeping = ReturnType<typeof useSweep>

export const SHORTCUTS = [
  { id: 'next', keys: 'j', label: 'Next memory' },
  { id: 'before', keys: 'k', label: 'Memory before' },
  { id: 'right', keys: 'y', label: 'That’s right' },
  { id: 'change', keys: 'e', label: 'Change its words' },
  { id: 'forget', keys: 'delete', label: 'Forget it' },
]

/** Each press is a decision about the memory on screen, however fast: the app tells a key held down once. */
export async function shortcut(id: string, sweep: Sweeping): Promise<void> {
  if (id === 'next') return sweep.step(1)
  if (id === 'before') return sweep.step(-1)
  const m = sweep.one()
  if (!m || m.gone !== null || !iii.env.online || sweep.shown.news() || !sweep.steady()) return
  if (id === 'change') return begin(m)
  if (isWriting(m)) return
  const answer = async () => {
    if (await (id === 'right' ? right(m) : forget(m))) sweep.opened.settled(m, id === 'right')
  }
  await once(mark(m), answer, true)
}

export function Sweep(props: { sweep: Sweeping }) {
  useJournal()
  return (
    <Row weight={1}>
      <Show when={roomy()}>
        <Side look={props.sweep.look} />
        <Divider vertical />
      </Show>
      <Column weight={1}>
        <Show when={!roomy()}>
          <Chips look={props.sweep.look} />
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
function useSide() {
  const late = useLate(createMemo(() => ({ all: memories(), at: moment(), learnt: learning() })))
  const tally = createMemo(() => tallied(late().all, late().at, late().learnt))
  return () => [
    {
      id: 'all',
      text: 'Everything',
      n: (memories().length + unread()) as number | null,
      hue: 'none' as const,
      group: 0,
    },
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
      n: l.id === 'gone' ? null : tally()[l.id],
      hue: 'none' as const,
      group: 1,
    })),
  ]
}

function Chips(props: { look: (to: string) => void }) {
  const all = useSide()
  return (
    <Scroll axis="horizontal" gap={8} padding={[10, 16]} testTag="chips">
      <For each={all()}>
        {(s) => (
          <Chip testTag={`show:${s.id}`} hue={s.hue} selected={show() === s.id} onPress={() => props.look(s.id)}>
            {`${s.text}  ${s.n ?? ''}`.trim()}
          </Chip>
        )}
      </For>
    </Scroll>
  )
}

function Side(props: { look: (to: string) => void }) {
  const { count: asked } = useQuestions()
  const all = createMemo(useSide())
  const row = (id: string) => all().find((s) => s.id === id)
  const ids = (group: number) => createMemo(() => all().flatMap((s) => (s.group === group ? [s.id] : [])))
  const line = (id: string) => (
    <ListRow
      testTag={`show:${id}`}
      title={row(id)?.text ?? ''}
      hue={row(id)?.hue}
      selected={show() === id}
      onPress={() => props.look(id)}
      trailing={
        <Text role="small" tone="muted">
          {row(id)?.n === null ? '' : String(row(id)?.n ?? '')}
        </Text>
      }
    />
  )
  const rules = () => places().flatMap((p) => (show() === p.bank || show() === 'all' ? [...rulesOf(p.bank)] : []))
  return (
    <Scroll width={SIDE} padding={[16, 0]} testTag="side">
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
      <Column padding={[18, 16, 0, 16]}>
        <Goings />
      </Column>
    </Scroll>
  )
}

/** Rows added in one go, on the way to one that is far down. */
const MORE = 300
/**
 * The rows of memories, each made once while its words stay what they are: a
 * day passes, and one that ends says so in other words.
 */
function rowsOf(): (some: readonly Memory[], at: Moment, unsaved: ReadonlySet<string>) => SweepRow[] {
  let [day, made] = [0, new WeakMap<Memory, SweepRow>()]
  return (some, at, unsaved) => {
    const today = midnight(at.clock, at.now)
    if (today !== day) [day, made] = [today, new WeakMap()]
    const time = (ms: number) => clockTime(at.clock, ms)
    return some.map((m) => {
      const had = m.until === null || m.gone !== null ? made.get(m) : undefined
      if (had && had.unsaved === unsaved.has(m.key)) return had
      const row = rowOf(m, at, time, unsaved.has(m.key))
      made.set(m, row)
      return row
    })
  }
}

function Table(props: { sweep: Sweeping }) {
  const { sweep } = props
  const source = createList<SweepRow>({ key: 'key' })
  /** How many rows are asked for: more as they are reached, and the one picked is among them. */
  const [most, setMost] = createSignal(ROWS)
  createEffect(() => {
    for (const what of [show, query, sort, times]) what()
    setMost(ROWS)
  })
  const wanted = createMemo(() => Math.max(most(), Math.ceil((sweep.at() + 30) / ROWS) * ROWS))
  const made = rowsOf()
  /** The rows it has, and which: others begin at the top, and come a part at a time. */
  const [held, setHeld] = createSignal(0)
  let which = ''
  createEffect(() => {
    const [rows, at, words] = [sweep.rows(), moment(), unsaved()]
    const asked = JSON.stringify([show(), sweep.q(), sort(), times()])
    const all = Math.min(rows.length, wanted())
    let some = Math.min(all, which === asked ? Math.max(untrack(held), ROWS) : ROWS)
    which = asked
    source.set(made(rows.slice(0, some), at, words))
    setHeld(some)
    if (some === all) return
    const more = (): boolean => {
      source.splice(some, 0, ...made(rows.slice(some, some + MORE), at, words))
      some = Math.min(all, some + MORE)
      setHeld(some)
      return some < all
    }
    onCleanup(everyStep(more, true))
  })
  const gone = () => show() === 'gone'
  const late = useLate(createMemo(() => ({ base: sweep.base(), at: moment(), learnt: learning() })))
  const sums = createMemo(() => summed(late().base, late().at, late().learnt))
  const columns = createMemo((): GridColumn<SweepRow>[] => {
    const { per, said, ending, learnt, last } = sums()
    const here = places().map((p) => ({ p, n: per.get(p.bank) ?? 0 }))
    const { ids, text } = laid()
    const n = sweep.rows().length
    const all: GridColumn<SweepRow>[] = [
      {
        id: 'text',
        title: !sweep.done()
          ? 'Looking…'
          : gone()
            ? `${count(n, 'one', 'ones')} not told`
            : count(n, 'memory', 'memories'),
        width: text,
        sortable: false,
        summary: {
          kind: 'text',
          text: gone() ? 'Kept, in case you want one back' : `${learnt} new today`,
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
                parts: said.map((value, i) => ({
                  value,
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
        value: whenCell,
        tone: quiet,
        summary: { kind: 'text', text: `${last} today` },
      },
      {
        id: 'told',
        title: 'Told',
        width: WIDTHS.told,
        sortable: !gone(),
        ...(ids.includes('last') ? { tone: endsSoon } : { value: howCell, tone: howTone }),
        ...(gone() ? {} : { summary: { kind: 'text' as const, text: `${ending} run${ending === 1 ? 's' : ''} out` } }),
      },
    ]
    return all.filter((c) => ids.includes(c.id as Id))
  })
  const onFilter = (id: string, value: JsonValue) => {
    if (id === 'where') sweep.look(show() === value ? 'all' : String(value))
    if (id === 'said') setTimes((n) => (n === value ? null : Number(value)))
  }
  return (
    <DataGrid
      testTag="table"
      weight={1}
      source={source}
      columns={columns()}
      sort={{ ...sort() }}
      selected={sweep.at() < held() ? sweep.rows()[sweep.at()]?.key : undefined}
      onSort={(id: string) => setSort((now) => turned(now, id))}
      onFilter={onFilter}
      onEndReached={() => setMost((n) => (n < sweep.rows().length ? n + ROWS : n))}
      onSelect={(key: string | number) => pick(sweep.rows().find((m) => m.key === key))}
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
              <Show when={m().gone === null} fallback={<Gone memory={m()} reveal={sweep.reveal} />}>
                <Text testTag="pane-meta" role="small" tone="muted">
                  {[heard(m(), moment()), ends(m().until, moment())].filter(Boolean).join(', ')}
                </Text>
              </Show>
            </Column>
            <Show
              when={m().gone === null}
              fallback={
                <Column padding={[14, 16, 0, 16]} visible={isWriting(m())}>
                  <Rewording memory={m()} read={sweep.shown.got} />
                </Column>
              }
            >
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
      <AlsoAbout memory={m()} onPick={props.sweep.reveal} />
    </>
  )
}

function Gone(props: { memory: Memory; reveal: (m: Memory) => void }) {
  const m = () => props.memory
  const now = () => (m().into ? memory(keyOf(m().bank, m().into ?? '')) : null)
  const line = () => {
    const when = dayTime(moment(), m().gone ?? 0)
    const other = elsewhere(m())
    if (other) return `It left here ${when}. The same words are told in ${other}.`
    if (!m().into) return `Forgotten ${when}. Kept on disk, told to nobody.`
    const by = now()
    if (saysTheSame(by, m())) return 'Another memory says the same now.'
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
          onPress={() => props.reveal(now() as Memory)}
        >
          See what it says now
        </Button>
      </Row>
    </Column>
  )
}
