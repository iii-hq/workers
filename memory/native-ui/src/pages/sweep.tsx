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
import { keyOf, type Memory } from '../model/api'
import { finder } from '../model/find'
import { fits, LOOKS, rowOf, type Sort, type SweepRow, sorted, turned } from '../model/sweep'
import { clockTime, count, midnight } from '../model/time'
import { day, ends, heard, subject } from '../model/words'
import {
  clock,
  countOf,
  learntOn,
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
} from '../store'
import { useQuestions } from '../tidying'
import { Busy, Heading, Open, type Opened, openPage, Unread, useOpened } from '../ui'
import { AlsoAbout, How, UsedToSay } from './memory'

const [show, setShow] = createSignal('all')
const [query, setQuery] = createSignal('')
const [sort, setSort] = createSignal<Sort>({ id: 'last', dir: 'desc' })
/** Only the ones said this many times. */
const [times, setTimes] = createSignal<number | null>(null)
const [picked, setPicked] = createSignal('')

export { query, setQuery }

const look = (to: string): void => {
  setShow(to)
  setTimes(null)
  setPicked('')
}

/** Shows one memory here, wherever it is asked from. */
export function reveal(m: Memory): void {
  if (!fits(m, untrack(show), moment(), learntOn(m))) look('all')
  setQuery('')
  setTimes(null)
  setPicked(m.key)
}

/** Rows the table gets at once. */
const ROWS = 100
/** Six and more are one bar. */
const OFTEN = 6
const roomy = (): boolean => iii.env.width === 0 || iii.env.width >= 1180

/** The rows, the one picked among them, and the way to the next one. */
export function useSweep() {
  const words = (m: Memory) => `${m.text} ${m.about.join(' ')}`
  const gone = useGone(() => (show() === 'gone' ? places().map((p) => p.bank) : []))
  const base = createMemo(() => {
    const look = show()
    const all =
      look === 'gone' ? stillGone(gone.all() ?? []) : those(memories(), (m, at, learnt) => fits(m, look, at, learnt))
    const finds = finder(query())
    return all.filter((m) => finds(words(m)))
  })
  const rows = createMemo(() => {
    const n = times()
    return sorted(n === null ? base() : base().filter((m) => Math.min(m.said, OFTEN) === n), places(), sort())
  })
  const at = createMemo(() => {
    const now = memory(picked())?.key ?? picked()
    return Math.max(
      0,
      rows().findIndex((m) => m.key === now),
    )
  })
  const one = () => rows()[at()] ?? null
  /** The order there was when it was picked: an answer moves the row, not the reader. */
  let order: readonly string[] = []
  createEffect(() => {
    if (!ready()) return
    for (const what of [picked, show, query, sort, times, gone.all]) what()
    order = untrack(rows).map((m) => m.key)
  })
  const opened = useOpened('', (m) => {
    const i = order.indexOf(m.key)
    const next = [...order.slice(i + 1), ...order.slice(0, Math.max(0, i)).reverse()].find((key) => memory(key))
    opened.leave()
    setPicked(next ?? '')
  })
  const step = (by: number) => {
    const next = rows()[at() + by]
    if (!next) return
    opened.leave()
    setPicked(next.key)
  }
  /** What the table says with no rows. */
  const none = () => {
    if (show() === 'gone' && gone.error()) return `Couldn’t read them: ${gone.error()}`
    if (show() === 'gone' && !gone.all()) return 'Reading…'
    const q = query().trim()
    return q ? `Nothing about “${q}”.` : 'Nothing it knows fits that.'
  }
  const beyond = () => (show() === 'gone' ? gone.beyond() : unread())
  return { base, rows, at, one, opened, step, none, beyond }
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
  if (!m || m.gone !== null || !iii.env.online) return
  if (id === 'change') return sweep.opened.edit(m)
  if (sweep.opened.editing()) return
  if (id === 'right' && (await right(m))) sweep.opened.settled(m, true)
  if (id === 'forget' && (await forget(m))) sweep.opened.settled(m, false)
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
    return [
      {
        id: 'text',
        title: gone()
          ? `${count(sweep.rows().length, 'one', 'ones')} not told`
          : count(sweep.rows().length, 'memory', 'memories'),
        width: 300,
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
        width: 128,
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
        width: 88,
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
        width: 92,
        tone: () => 'muted',
        summary: { kind: 'text', text: `${today((m) => m.gone ?? m.last)} today` },
      },
      {
        id: 'told',
        title: 'Told',
        width: 116,
        sortable: !gone(),
        tone: (row) => (row.ends ? 'attention' : 'muted'),
        ...(gone() ? {} : { summary: { kind: 'text' as const, text: `${ending} run${ending === 1 ? 's' : ''} out` } }),
      },
    ]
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
      selected={sweep.one()?.key}
      onSort={(id: string) => setSort((now) => turned(now, id))}
      onFilter={onFilter}
      onEndReached={() => setMost((n) => (n < sweep.rows().length ? n + ROWS : n))}
      onSelect={(key: string | number) => {
        sweep.opened.leave()
        setPicked(String(key))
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
  const m = createMemo<Memory | null>(() => sweep.one())
  return (
    <Scroll width={372} testTag="pane">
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
                  {`${sweep.at() + 1} of ${sweep.rows().length}`}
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
              <Here memory={m()} opened={sweep.opened} />
            </Show>
            <Column height={20} />
          </>
        )}
      </Show>
    </Scroll>
  )
}

function Here(props: { memory: Memory; opened: Opened }) {
  const m = () => props.memory
  return (
    <>
      <Column padding={[14, 16, 0, 16]}>
        <Divider />
        <Column padding={[8, 0, 0, 0]}>
          <Open memory={m()} opened={props.opened} all={() => openPage(m())} />
        </Column>
      </Column>
      <How memory={m()} />
      <UsedToSay memory={m()} />
      <AlsoAbout memory={m()} onPick={reveal} />
    </>
  )
}

function Gone(props: { memory: Memory }) {
  const m = () => props.memory
  const now = () => (m().into ? memory(keyOf(m().bank, m().into ?? '')) : null)
  const line = () => {
    const when = day(moment(), m().gone ?? 0)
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
        <Busy testTag="pane-back" kind="outline" visible={!m().into} act={() => bringBack(m())}>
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
