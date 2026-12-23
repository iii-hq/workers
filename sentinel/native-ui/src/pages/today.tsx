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
import { dailyOf, hoursOf, lastHours, slotText, spread } from '../model/hours'
import { asksYou, isLooking, isOpen, type Card as ProblemCard, silence as silenceOf } from '../model/problems'
import { count, HOUR } from '../model/time'
import { errorsText, lineOf, rowLine, upper } from '../model/words'
import {
  cards,
  clock,
  type Done,
  day,
  dayKnown,
  done,
  health,
  here,
  hero,
  hueOf,
  isActing,
  month,
  now,
  reading,
  view,
} from '../store'
import { Gap, LastOne, Later, Many, Section, SilenceSheet, Standing } from '../ui'

/** Cards at a time: each has a line of its standing and two buttons. */
const CARDS = 8

/** What is first on the page: those that wait, those an agent is on, and in its place what was just decided. */
interface Item {
  id: string
  card: ProblemCard | null
  done: Done | null
}

function items(): Item[] {
  const all = [...view().needs, ...view().looking].map((c) => ({ id: idOf(c), card: c, done: null }))
  const there = new Set(all.map((i) => i.id))
  return [...all, ...done().flatMap((d) => (there.has(d.id) ? [] : [{ id: d.id, card: null, done: d }]))]
}

export function Today() {
  const [silencing, setSilencing] = createSignal<Problem | null>(null)
  return (
    <Column gap={20} padding={[16, 0, 32, 0]} testTag="today">
      <Column gap={4} padding={[0, 16]} testTag="hero">
        <Text role="display">{hero().title}</Text>
        <Text tone="secondary">{hero().line}</Text>
      </Column>
      <Column gap={10} padding={[0, 16]} visible={items().length > 0}>
        <Many of={items()} id={(i) => i.id} some={CARDS} still testTag="needs">
          {(i) => (
            <Show
              when={i().card}
              fallback={<Show when={i().done}>{(d: Accessor<Done>) => <DoneRow done={d()} />}</Show>}
            >
              {(c: Accessor<ProblemCard>) => (
                <Show when={isLooking(c())} fallback={<Need card={c()} onSilence={() => setSilencing(c().problem)} />}>
                  <Looking card={c()} />
                </Show>
              )}
            </Show>
          )}
        </Many>
      </Column>
      <Later>
        <LastDay />
        <Rest />
      </Later>
      <SilenceSheet of={silencing()} onClose={() => setSilencing(null)} />
    </Column>
  )
}

export const idOf = (c: ProblemCard): string => c.problem.id

/** One that needs a person: what it is, how it goes, and the two things to do about it. */
export function Need(props: {
  card: ProblemCard
  onSilence: () => void
  /** False just after it became another problem's: no press is meant for it. */
  steady?: boolean
}) {
  const p = () => props.card.problem
  const id = () => p().id
  const busy = () => isActing(id())
  const line = () => lineOf(props.card, hoursOf(month(), id()), clock(), now())
  const with_ = () => view().with.find((w) => w.head.problem.id === id())?.rows ?? []
  const can = () => iii.env.online && props.steady !== false
  const find = async () => {
    const asked = p()
    if (await findOut(asked)) openProblem(asked.id)
  }
  return (
    <Card
      testTag={`need:${id()}`}
      tone={props.card.going ? 'danger' : props.card.back ? 'warning' : 'default'}
      gap={10}
      onPress={() => openProblem(id())}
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
                testTag={`find-out:${id()}`}
                kind="primary"
                weight={1}
                loading={busy()}
                enabled={can()}
                onPress={() => void find()}
              >
                Find out why
              </Button>
              <Button testTag={`silence:${id()}`} kind="outline" enabled={can() && !busy()} onPress={props.onSilence}>
                Silence
              </Button>
            </>
          }
        >
          <Button testTag={`why:${id()}`} kind="outline" weight={1} onPress={() => openProblem(id())}>
            {p().brief?.hasFix ? 'See why and fix it' : 'See why'}
          </Button>
          <Button
            testTag={`solved:${id()}`}
            kind="outline"
            loading={busy()}
            enabled={can()}
            onPress={() =>
              void close(
                p(),
                false,
                with_().map((c) => c.problem),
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
  const id = () => props.card.problem.id
  return (
    <Card
      testTag={`looking:${id()}`}
      tone={asksYou(props.card) ? 'warning' : 'default'}
      gap={4}
      onPress={() => openProblem(id())}
    >
      <Row gap={8} align="center">
        <Icon name={asksYou(props.card) ? 'message-circle' : 'search'} size={16} />
        <Text role="smallStrong" weight={1} maxLines={1}>
          {asksYou(props.card) ? 'Its agent waits for your answer' : 'An agent is looking'}
        </Text>
        <Timestamp at={here(props.card.look?.startedAt)} style="elapsed" role="codeSmall" tone="muted" />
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
        loading={isActing(props.done.id)}
        enabled={iii.env.online}
        onPress={() => void undo(props.done.ids)}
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
    const all = heard().map((c) => ({
      c,
      counts: spread(hoursOf(day(), c.problem.id), slots()[0].from, HOUR, slots().length),
    }))
    const known = dayKnown()
    return slots().map((slot, i) => {
      const inIt = all
        .filter((r) => r.counts[i] > 0)
        .map((r) => ({ c: r.c, n: r.counts[i] }))
        .sort((a, b) => b.n - a.n)
      const tone: Tone = inIt.some((r) => r.c.going) ? 'danger' : inIt.some((r) => r.c.back) ? 'warning' : 'faint'
      return { slot, inIt, tone, n: inIt.reduce((n, r) => n + r.n, 0), known: slot.from >= known }
    })
  })
  const total = () => bars().reduce((n, b) => n + b.n, 0)
  /** Every hour of it was read. */
  const whole = () => bars().every((b) => b.known)
  /** `44 errors`; with none, whether that is known of the whole day. */
  const said = () => (total() ? count(total(), 'error') : whole() ? 'No errors' : 'None known')
  /** The hour picked; before that, the one with the most. */
  const selected = () => {
    const at = picked()
    if (at !== null) return at
    const counts = bars().map((b) => b.n)
    return counts.lastIndexOf(Math.max(...counts))
  }
  return { bars, total, whole, said, selected, pick: setPicked }
}

/** Bars of errors: none is a tick, and what nobody read is nothing at all. */
export const barsOf = (bars: readonly { n: number; known: boolean }[]): (number | null)[] =>
  bars.map((b) => (b.n || b.known ? b.n : null))

function LastDay() {
  const { bars, said, selected, pick } = useLastDay()
  const it = () => bars()[selected()]
  return (
    <Show when={day()}>
      <Section testTag="last-day" title="LAST 24 HOURS" aside={said()}>
        <Column gap={6}>
          <Chart
            testTag="hours"
            kind="bar"
            height={84}
            min={0}
            zeros
            series={barsOf(bars())}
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
            <Text testTag="hour-errors">
              {it()?.n ? count(it().n, 'error') : it()?.known ? 'No errors' : 'None known'}
            </Text>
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
        <Gap from={bars()[0].slot.from} />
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

/** What is open and waits for nobody: with which it came, what is left, and what is not worth a look. */
export function AlsoOpen() {
  return (
    <>
      <Many of={view().with} id={(w) => idOf(w.head)} some={CARDS} testTag="withs">
        {(w) => (
          <Section
            testTag={`with:${idOf(w().head)}`}
            title={`CAME WITH “${w().head.problem.title}”`}
            aside="the agent says so"
            rows
          >
            <Column>
              <Many of={w().rows} id={idOf} testTag={`with:${idOf(w().head)}`}>
                {(c) => <ProblemRow card={c()} />}
              </Many>
            </Column>
          </Section>
        )}
      </Many>
      <Show when={view().also.length}>
        <Section testTag="also" title="ALSO OPEN" rows>
          <Column>
            <Many of={view().also} id={idOf} testTag="also">
              {(c) => <ProblemRow card={c()} />}
            </Many>
          </Column>
        </Section>
      </Show>
      <Show when={view().noise.length}>
        <Section testTag="noise" title="NOT WORTH A LOOK" aside="sentinel says so" rows>
          <Column>
            <Many of={view().noise} id={idOf} testTag="noise">
              {(c) => <ProblemRow card={c()} />}
            </Many>
          </Column>
        </Section>
      </Show>
    </>
  )
}

function Rest() {
  return (
    <Column gap={20}>
      <AlsoOpen />
      <Column>
        <Divider />
        <ListRow
          testTag="silenced"
          icon="bell"
          title={silencedTitle()}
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

/** How many are silenced, with those the reading left out. */
export const silencedMany = (): number => view().silenced.length + (reading()?.moreSilenced ?? 0)

/**
 * Of the silenced: those still counted, the older ones nobody can tell that of,
 * and in words those of a worker that is ignored.
 */
export function silencedKnown(): { heard: number; older: number; unread: string | null } {
  const deaf = view().silenced.filter((c) => c.ignored)
  const more = reading()?.moreSilenced ?? 0
  const older = health()?.unread.length ? more : 0
  const workers = new Set(deaf.map((c) => c.problem.worker)).size
  return {
    heard: view().silenced.length - deaf.length + more - older,
    older,
    unread: deaf.length ? `${deaf.length} of ${workers === 1 ? 'an ignored worker' : 'ignored workers'}` : null,
  }
}

/** `3 silenced`; `1 silenced, and 2 of an ignored worker`. */
const silencedTitle = (): string => {
  const { heard, older, unread } = silencedKnown()
  const many = heard + older
  if (!many) return unread ? `Silenced: ${unread}` : 'Nothing is silenced'
  return `${many} silenced${unread ? `, and ${unread}` : ''}`
}

/** The silence that is about to end. */
const nearest = (): string | null => {
  const [first] = view().silenced
  const { heard, older } = silencedKnown()
  const counted = heard && !older ? 'All still counted' : null
  const s = first && !first.ignored ? silenceOf(first.problem) : null
  return s && s.done / s.of > 0.8 ? `${first.problem.title} is close to coming back, ${s.done} of ${s.of}` : counted
}

// ── Search ──────────────────────────────────────────────────────────────────

/** What was asked of the worker, and how far it is: only its answer says that no problem has the words. */
export interface Asked {
  words: string
  state: 'few' | 'asking' | 'failed' | 'done'
  error: string
  /** Found, and not among those it answered with. */
  more: number
}

/** The problems that hold the words, the ones here first. */
export function Found(props: { cards: readonly ProblemCard[]; asked: Asked }) {
  const none = (): { title: string; line: string } => {
    const { state, error } = props.asked
    if (state === 'few') return { title: 'Type a little more', line: 'It looks from two letters on.' }
    if (state === 'asking') return { title: 'Looking…', line: 'In what every error said, its function and its worker.' }
    if (state === 'failed')
      return { title: 'Couldn’t look in all of them', line: `None of those here says that. ${upper(error)}` }
    return { title: 'No problem says that', line: 'It looks in what the error said, its function and its worker.' }
  }
  return (
    <Column padding={[12, 0, 32, 0]} testTag="found">
      <Show
        when={props.cards.length}
        fallback={<EmptyState testTag="none" icon="search" title={none().title} description={none().line} />}
      >
        <Section title={props.asked.words ? 'FOUND' : 'ALL OPEN'} rows>
          <Column>
            <Many of={props.cards} id={idOf} testTag="found">
              {(c) => (
                <ProblemRow
                  card={c()}
                  line={[
                    c().problem.worker,
                    c().problem.fn,
                    isOpen(c().problem) ? null : c().problem.status === 'ignored' ? 'silenced' : 'closed',
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                />
              )}
            </Many>
          </Column>
        </Section>
        <FoundMore asked={props.asked} />
      </Show>
    </Column>
  )
}

/** What the list of the found leaves out, under it. */
export function FoundMore(props: { asked: Asked }) {
  const said = () => {
    const { words, state, more } = props.asked
    if (!words) return reading()?.more ? `And ${count(reading()?.more ?? 0, 'older one')}. Type to find them.` : null
    if (state === 'failed') return `Only among those here: ${props.asked.error}`
    if (state === 'asking') return 'Looking in the others…'
    return more ? `And ${more} more. Say more of what it said to find them.` : null
  }
  return (
    <Text testTag="found-more" role="small" tone="muted" padding={[12, 16]} visible={!!said()}>
      {said() ?? ''}
    </Text>
  )
}
