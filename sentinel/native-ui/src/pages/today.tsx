/**
 * What needs a person now (N11), on a narrow window: the problems with what
 * to do about each, the last 24 hours, and the rest under them.
 */

import {
  type Accessor,
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Icon,
  iii,
  ListRow,
  Row,
  Show,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { close, findOut, openProblem, undo } from '../actions'
import type { Problem } from '../model/api'
import { between, dailyOf, hoursOf, lastHours, slotText } from '../model/hours'
import { isOpen, type Card as ProblemCard } from '../model/problems'
import { count } from '../model/time'
import { heroOf, lineOf, rowLine } from '../model/words'
import { cards, clock, type Done, day, done, hueOf, month, now, reading, view } from '../store'
import { LastOne, Section, SilenceSheet, Standing } from '../ui'

export function Today() {
  const [silencing, setSilencing] = createSignal<Problem | null>(null)
  const hero = createMemo(() => heroOf(view().needs, view().looking))
  return (
    <Column gap={20} padding={[16, 0, 32, 0]} testTag="today">
      <Column gap={4} padding={[0, 16]} testTag="hero">
        <Text role="display">{hero().title}</Text>
        <Text tone="secondary">{hero().line}</Text>
      </Column>
      <Column gap={10} padding={[0, 16]} visible={view().needs.length + view().looking.length + done().length > 0}>
        <For each={view().needs}>{(c) => <Need card={c} onSilence={() => setSilencing(c.problem)} />}</For>
        <For each={view().looking}>{(c) => <Looking card={c} />}</For>
        <For each={done()}>{(d) => <DoneRow done={d} />}</For>
      </Column>
      <LastDay />
      <Rest />
      <SilenceSheet of={silencing()} onClose={() => setSilencing(null)} />
    </Column>
  )
}

const errorsText = (c: ProblemCard) => count(c.lately || c.problem.count, 'error')

/** One that needs a person: what it is, how it goes, and the two things to do about it. */
export function Need(props: { card: ProblemCard; onSilence: () => void }) {
  const p = () => props.card.problem
  const id = props.card.problem.id
  const [busy, setBusy] = createSignal(false)
  const line = () => lineOf(props.card, hoursOf(month(), id), clock(), now())
  const with_ = () => view().with.find((w) => w.head.problem.id === id)?.rows ?? []
  const go = async (act: () => Promise<unknown>) => {
    if (busy()) return
    setBusy(true)
    try {
      await act()
    } finally {
      setBusy(false)
    }
  }
  return (
    <Card
      testTag={`need:${id}`}
      tone={props.card.going ? 'danger' : props.card.back ? 'warning' : 'default'}
      gap={10}
      onPress={() => openProblem(id)}
    >
      <Column gap={4}>
        <Standing card={props.card} end={<Text role="codeSmall">{errorsText(props.card)}</Text>} />
        <Text role="strong" maxLines={2}>
          {p().title}
        </Text>
        <LastOne card={props.card} line={line()} />
      </Column>
      <Row gap={8}>
        <Show
          when={props.card.found}
          fallback={
            <>
              <Button
                testTag={`find-out:${id}`}
                kind="primary"
                weight={1}
                loading={busy()}
                enabled={iii.env.online}
                onPress={() => void go(async () => (await findOut(p())) && openProblem(id))}
              >
                Find out why
              </Button>
              <Button testTag={`silence:${id}`} kind="outline" enabled={iii.env.online} onPress={props.onSilence}>
                Silence
              </Button>
            </>
          }
        >
          <Button testTag={`why:${id}`} kind="outline" weight={1} onPress={() => openProblem(id)}>
            {p().brief?.hasFix ? 'See why and fix it' : 'See why'}
          </Button>
          <Button
            testTag={`solved:${id}`}
            kind="outline"
            loading={busy()}
            enabled={iii.env.online}
            onPress={() =>
              void go(() =>
                close(
                  p(),
                  false,
                  with_().map((c) => c.problem),
                ),
              )
            }
          >
            Solved
          </Button>
        </Show>
      </Row>
    </Card>
  )
}

/** One an agent is reading now. */
function Looking(props: { card: ProblemCard }) {
  const id = props.card.problem.id
  return (
    <Card testTag={`looking:${id}`} gap={4} onPress={() => openProblem(id)}>
      <Row gap={8} align="center">
        <Icon name="search" size={16} />
        <Text role="smallStrong" weight={1} maxLines={1}>
          An agent is looking
        </Text>
        <Timestamp at={props.card.look?.startedAt} style="elapsed" role="codeSmall" tone="muted" />
      </Row>
      <Text role="strong" maxLines={2}>
        {props.card.problem.title}
      </Text>
      <Text role="small" tone="secondary">
        {props.card.problem.worker}
      </Text>
    </Card>
  )
}

/** A decision that was just taken, and its way back. */
function DoneRow(props: { done: Done }) {
  const [busy, setBusy] = createSignal(false)
  const back = async () => {
    if (busy()) return
    setBusy(true)
    try {
      await undo(props.done.ids)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Row gap={10} align="center" testTag={`done:${props.done.id}`} padding={[4, 0]}>
      <Icon name="circle-check" size={18} tone="muted" />
      <Column weight={1}>
        <Text maxLines={1}>{props.done.title}</Text>
        <Text role="small" tone="muted" maxLines={2}>
          {props.done.said}
        </Text>
      </Column>
      <Button
        testTag={`undo:${props.done.id}`}
        kind="outline"
        small
        loading={busy()}
        enabled={iii.env.online}
        onPress={() => void back()}
      >
        Undo
      </Button>
    </Row>
  )
}

// ── The last 24 hours ───────────────────────────────────────────────────────

/** What is told in the hours: not what a person silenced, nor what is not worth one. */
const heard = () => cards().filter((c) => c.problem.relevant && c.problem.status !== 'ignored')

export function useLastDay() {
  const [picked, setPicked] = createSignal<number | null>(null)
  const slots = createMemo(() => lastHours(clock(), now()))
  const bars = createMemo(() => {
    const all = heard().map((c) => ({ c, h: hoursOf(day(), c.problem.id) }))
    return slots().map((slot) => {
      const inIt = all
        .map(({ c, h }) => ({ c, n: between(h, slot.from, slot.to) }))
        .filter((r) => r.n > 0)
        .sort((a, b) => b.n - a.n)
      const tone: Tone = inIt.some((r) => r.c.going) ? 'danger' : inIt.some((r) => r.c.back) ? 'warning' : 'faint'
      return { slot, inIt, tone, n: inIt.reduce((n, r) => n + r.n, 0) }
    })
  })
  const total = () => bars().reduce((n, b) => n + b.n, 0)
  /** The hour picked; before that, the one with the most. */
  const selected = () => {
    const at = picked()
    if (at !== null) return at
    const counts = bars().map((b) => b.n)
    return counts.lastIndexOf(Math.max(...counts))
  }
  return { bars, total, selected, pick: setPicked }
}

function LastDay() {
  const { bars, total, selected, pick } = useLastDay()
  const it = () => bars()[selected()]
  return (
    <Show when={day()}>
      <Section testTag="last-day" title="LAST 24 HOURS" aside={total() ? count(total(), 'error') : 'No errors'}>
        <Column gap={6}>
          <Chart
            testTag="hours"
            kind="bar"
            height={84}
            min={0}
            series={bars().map((b) => b.n)}
            tones={bars().map((b) => b.tone)}
            labels={bars().map((b) => b.slot.label)}
            selected={selected()}
            onSelect={(i: number) => pick(i)}
          />
          <Row justify="spaceBetween">
            {[0, 6, 12, 18].map((i) => (
              <Text role="codeSmall" tone="muted">
                {bars()[i]?.slot.label ?? ''}
              </Text>
            ))}
            <Text role="codeSmall" tone="muted">
              now
            </Text>
          </Row>
        </Column>
        <Card testTag="hour" gap={0} padding={[12, 0, 4, 0]}>
          <Row gap={12} padding={[0, 16, 8, 16]}>
            <Text role="code" weight={1} testTag="hour-title">
              {it() ? slotText(clock(), it().slot) : ''}
            </Text>
            <Text testTag="hour-errors">{it()?.n ? count(it().n, 'error') : 'No errors'}</Text>
          </Row>
          <For each={it()?.inIt ?? []}>
            {(r) => (
              <ListRow
                testTag={`hour:${r.c.problem.id}`}
                hue={hueOf(r.c.problem.worker)}
                title={r.c.problem.title}
                trailing={
                  <Text role="code" tone="muted">
                    {String(r.n)}
                  </Text>
                }
                onPress={() => openProblem(r.c.problem.id)}
              />
            )}
          </For>
        </Card>
      </Section>
    </Show>
  )
}

// ── The rest ────────────────────────────────────────────────────────────────

/** One that waits for nobody: when it came, what it is, and how many. */
export function ProblemRow(props: {
  card: ProblemCard
  selected?: boolean
  line?: string
  onPress?: () => void
  testTag?: string
}) {
  const p = () => props.card.problem
  const line = () => {
    const h = hoursOf(month(), p().id)
    return props.line ?? rowLine(props.card, h, clock(), now(), dailyOf(h, clock(), now()))
  }
  return (
    <ListRow
      testTag={props.testTag ?? `row:${p().id}`}
      time={props.card.stretch.since}
      timeTone="muted"
      zone={clock().timezone}
      hue={hueOf(p().worker)}
      title={p().title}
      subtitle={line()}
      selected={props.selected}
      trailing={
        <Text role="code" tone="muted">
          {String(props.card.lately || p().count)}
        </Text>
      }
      onPress={props.onPress ?? (() => openProblem(p().id))}
    />
  )
}

function Rest() {
  return (
    <Column gap={20}>
      <For each={view().with}>
        {(w) => (
          <Section
            testTag={`with:${w.head.problem.id}`}
            title={`CAME WITH “${w.head.problem.title}”`}
            aside="the agent says so"
            rows
          >
            <Column>
              <For each={w.rows}>{(c) => <ProblemRow card={c} />}</For>
            </Column>
          </Section>
        )}
      </For>
      <Show when={view().also.length}>
        <Section testTag="also" title="ALSO OPEN" rows>
          <Column>
            <For each={view().also}>{(c) => <ProblemRow card={c} />}</For>
          </Column>
        </Section>
      </Show>
      <Show when={view().noise.length}>
        <Section testTag="noise" title="NOT WORTH A LOOK" aside="sentinel says so" rows>
          <Column>
            <For each={view().noise}>{(c) => <ProblemRow card={c} />}</For>
          </Column>
        </Section>
      </Show>
      <Column>
        <Divider />
        <ListRow
          testTag="silenced"
          icon="bell"
          title={view().silenced.length ? `${view().silenced.length} silenced` : 'Nothing is silenced'}
          subtitle={nearest()}
          chevron
          onPress={() => void iii.nav.push('quiet')}
        />
      </Column>
      <Show when={reading()?.more}>
        {(more: Accessor<number>) => (
          <Text role="small" tone="muted" testTag="more" padding={[0, 16]}>
            {`And ${count(more(), 'older problem')} that ${more() === 1 ? 'is' : 'are'} not shown here. Search finds them.`}
          </Text>
        )}
      </Show>
    </Column>
  )
}

/** The silence that is about to end. */
const nearest = (): string | null => {
  const [first] = view().silenced
  const p = first?.problem
  if (!p || p.rule?.kind !== 'occurrences' || !p.from) return view().silenced.length ? 'All still counted' : null
  const gone = p.count - p.from.count
  return gone / p.rule.count > 0.8
    ? `${p.title} is close to coming back, ${gone} of ${p.rule.count}`
    : 'All still counted'
}

// ── Search ──────────────────────────────────────────────────────────────────

/** The problems that hold every word, the open ones first. */
export function Found(props: { cards: readonly ProblemCard[]; query: string; searching?: boolean }) {
  return (
    <Column padding={[12, 0, 32, 0]} testTag="found">
      <Show
        when={props.cards.length}
        fallback={
          <EmptyState
            testTag="none"
            icon="search"
            title="No problem says that"
            description="It looks in what the error said, its function and its worker."
          />
        }
      >
        <Section title={props.query ? 'FOUND' : 'ALL OPEN'} rows>
          <Column>
            <For each={props.cards}>
              {(c) => (
                <ProblemRow
                  card={c}
                  line={[
                    c.problem.worker,
                    c.problem.fn,
                    isOpen(c.problem) ? null : c.problem.status === 'ignored' ? 'silenced' : 'closed',
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                />
              )}
            </For>
          </Column>
        </Section>
      </Show>
    </Column>
  )
}
