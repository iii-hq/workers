/**
 * What it learnt, in a wide window (M18): five weeks of days, which chat
 * taught what to which place, and every memory of the stretch, in order.
 */

import {
  Chart,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  Flow,
  For,
  iii,
  Row,
  Scroll,
  Segmented,
  Show,
  Text,
  type Tone,
} from '@iii-dev/native-ui'
import type { Memory } from '../model/api'
import { flowOf, inFlow } from '../model/flow'
import { DAY, parts, WEEKDAYS } from '../model/time'
import { day } from '../model/words'
import { FAR, journal, lastDays, memory, moment, places, reach, useJournal } from '../store'
import { drawn, Heading, ROWS, useRising } from '../ui'
import { Cut, cutBefore, DayRow, linesOf, More, useOneByOne } from './week'

const SPANS = [
  { days: 1, text: 'Today', said: 'learnt today' },
  { days: 7, text: '7 days', said: 'learnt in 7 days' },
  { days: FAR, text: '5 weeks', said: 'learnt in 5 weeks' },
]
/** Rows drawn at first, and with each More. */
const [span, setSpan] = createSignal(1)
/** One day, by where it starts, over the span. */
const [only, setOnly] = createSignal<number | null>(null)

export function LearntWide(props: { all: (m: Memory) => void }) {
  useJournal()
  reach(FAR)
  const days = () => lastDays(FAR)
  const at = createMemo(() => days().findIndex((d) => d.start === only()))
  const from = () => (at() < 0 ? Math.max(0, days().length - SPANS[span()].days) : at())
  const to = () => (at() < 0 ? days().length : at() + 1)
  const inside = () => days().slice(from(), to())
  const [node, setNode] = createSignal('')
  const lines = createMemo(() => {
    const first = days()[from()]
    if (!first) return []
    return linesOf(journal()?.entries ?? [], first.start, days()[to()]?.start ?? moment().now + DAY)
  })
  const flow = createMemo(() => flowOf(lines(), (key) => memory(key), places()))
  const shown = createMemo(() =>
    node() ? lines().filter((l) => inFlow(l, node(), flow(), (key) => memory(key))) : lines(),
  )
  // Other days, other chats.
  createEffect(() => {
    from()
    to()
    setNode('')
  })
  const { opened, rights } = useOneByOne(shown, () => `${days()[from()]?.start} ${to()} ${node()}`)
  const sum = (of: 'learnt' | 'dropped') => inside().reduce((n, d) => n + d[of], 0)
  const said = () => {
    if (at() < 0) return SPANS[span()].said
    const name = day(moment(), only() ?? 0)
    return ['today', 'yesterday'].includes(name) ? `learnt ${name}` : `learnt on ${name}`
  }
  const label = (start: number) => {
    const p = parts(moment().clock, start)
    return `${WEEKDAYS[p.weekday]} ${p.day}`
  }
  const pick = (i: number) => {
    const start = days()[i]?.start ?? null
    // Today has a name of its own, and a second tap goes back to the span.
    const today = i === days().length - 1
    if (today) setSpan(0)
    setOnly((now) => (today || start === now ? null : start))
  }
  const lit = (tone: Tone) => days().map((_, i) => (i >= from() && i < to() ? tone : 'faint')) as Tone[]
  return (
    <Column weight={1} testTag="learnt-wide">
      <Row gap={20} align="start" padding={[16, 16, 12, 16]}>
        <Column width={232} gap={2}>
          <Text testTag="span-learnt" role="display" size={44} text={String(sum('learnt'))} />
          <Text testTag="span-said" role="strong" text={said()} />
          <Text role="small" tone="muted" text={sum('dropped') ? `${sum('dropped')} dropped or replaced` : ''} />
          <Column padding={[10, 0, 0, 0]}>
            <Segmented
              testTag="span"
              compact
              options={[...SPANS.map((s) => s.text), ...(at() < 0 ? [] : [label(only() ?? 0)])]}
              selected={at() < 0 ? span() : SPANS.length}
              onSelect={(i: number) => {
                if (i === SPANS.length) return
                setOnly(null)
                setSpan(i)
              }}
            />
          </Column>
        </Column>
        <Column weight={1}>
          <Chart
            testTag="far-bars"
            kind="bar"
            stack="opposed"
            height={140}
            axes
            zeros
            a11yLabel="Learnt and dropped a day, the last five weeks"
            series={[days().map((d) => d.learnt), days().map((d) => d.dropped)]}
            hues={['green', 'none']}
            tones={[lit('success'), 'muted']}
            legend={['Learnt', 'Dropped or replaced']}
            labels={days().map((d) => label(d.start))}
            selected={at() < 0 ? null : at()}
            onSelect={pick}
          />
        </Column>
      </Row>
      <Divider />
      <Row weight={1}>
        <Scroll width={iii.env.width && iii.env.width < 1240 ? 400 : 620} padding={16} testTag="flow-side">
          <Show
            when={flow().links.length}
            fallback={
              <Text tone="muted" testTag="no-flow" visible={!cutBefore(inside()[0]?.start ?? 0)}>
                No chat taught it anything {at() < 0 ? 'in this time' : 'that day'}.
              </Text>
            }
          >
            <Flow
              testTag="flow"
              columns={flow().columns}
              links={flow().links}
              titles={['In which chat', 'Where it is told']}
              selected={node() || null}
              onSelect={(id: string) => setNode((now) => (now === id ? '' : id))}
              a11yLabel="Which chat taught what to which place"
            />
          </Show>
        </Scroll>
        <Divider vertical />
        <Rows
          lines={shown()}
          of={`${from()} ${to()} ${node()}`}
          from={inside()[0]?.start ?? 0}
          head={`${shown().filter((l) => l.kind === 'learnt').length} learnt, ${shown().filter((l) => l.kind !== 'learnt').length} dropped`}
          row={(row) => <DayRow row={row} lines={shown()} opened={opened} right={rights()} dated all={props.all} />}
        />
      </Row>
    </Column>
  )
}

function Rows(props: {
  lines: readonly { row: string; text: string }[]
  /** Of which days, and which chat. */
  of: string
  /** Where the days on screen begin. */
  from: number
  head: string
  row: (row: string) => ReturnType<typeof DayRow>
}) {
  const [most, setMost] = createSignal(ROWS)
  createEffect(() => {
    void props.lines
    setMost(ROWS)
  })
  const some = createMemo(() => drawn(props.lines, most()))
  const rows = useRising(some, () => props.of)
  return (
    <Scroll weight={1} testTag="span-rows">
      <Column padding={[16, 16, 8, 16]}>
        <Heading testTag="span-head" text={props.head} />
      </Column>
      <Divider />
      <For each={props.lines.slice(0, rows()).map((l) => l.row)}>{props.row}</For>
      <More left={props.lines.length - some()} more={() => setMost((n) => n + ROWS)} />
      <Cut from={props.from} visible={props.lines.length <= some()} />
      <Show when={!props.lines.length && !cutBefore(props.from)}>
        <EmptyState
          testTag="span-none"
          icon="calendar"
          title="Nothing then"
          description="No chat taught it anything."
        />
      </Show>
    </Scroll>
  )
}
