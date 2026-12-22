/**
 * The problems as lanes over one axis of time: on a phone, a page (N11 B);
 * on a wide window, the other half of the first page (N19), with the errors
 * of all of them under the same hours and the problem picked beside.
 */

import {
  type Accessor,
  Card,
  Chart,
  CodeView,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Switch,
  Text,
  Timeline,
} from '@iii-dev/native-ui'
import { openProblem } from '../actions'
import type { Problem } from '../model/api'
import {
  around,
  barText,
  barTime,
  laneCards,
  lanesHero,
  lanesOf,
  RANGES,
  type Range,
  togetherText,
  windowOf,
} from '../model/lanes'
import { isLooking, isOpen, type Card as ProblemCard } from '../model/problems'
import { errorsText, firstSentence, headerDay, problemHero, SURE } from '../model/words'
import { card, clock, day, hoursError, hueOf, load, month, now, reading, view } from '../store'
import { isWide, Notice, Section, SilenceSheet, Standing, Waiting, zoneLine } from '../ui'
import { Actions, useSubject } from './problem'
import { Need, ProblemRow } from './today'

const LABELS = 276

/** Kept while the app runs: coming back from a page shows the same thing. */
const [range, setRange] = createSignal<Range>(1)
const [silenced, setSilenced] = createSignal(true)
const [picked, setPicked] = createSignal<string | null>(null)

export { range, setRange }

function useLanes(narrow: boolean) {
  const lanes = createMemo(() => {
    // On a phone the silenced ones have a page of their own.
    const cards = laneCards(view(), !narrow && silenced())
    const at: Range = narrow && range() === 0 ? 1 : range()
    return lanesOf({
      cards,
      day: day(),
      month: month(),
      range: at,
      window: windowOf(at, clock(), now(), narrow),
      clock: clock(),
      now: now(),
      hueOf,
      brief: narrow,
    })
  })
  const shown = () => lanes().cards.find((c) => c.problem.id === picked()) ?? lanes().cards[0]
  const hero = () => lanesHero(lanes(), view(), month(), clock(), now(), range())
  return { lanes, shown, hero }
}

const None = () => (
  <EmptyState
    testTag="no-lanes"
    icon="radar"
    title="No problem is open"
    description="Each one that comes gets a lane here, with a mark for each error."
  />
)

// ── On a phone ──────────────────────────────────────────────────────────────

export function DayPage() {
  return (
    <Show when={isWide()} fallback={<Narrow />}>
      <Page
        testTag="day"
        title="The day"
        subtitle={subtitle()}
        actions={
          <Segmented
            testTag="range"
            compact
            options={[...RANGES]}
            selected={range()}
            onSelect={(i: number) => setRange(i as Range)}
          />
        }
        top={<Notice />}
      >
        <Show when={reading()} fallback={<Waiting what="the problems" />}>
          <Lanes />
        </Show>
      </Page>
    </Show>
  )
}

const subtitle = () => (reading() ? `${headerDay(clock(), now())} · ${zoneLine(clock())}` : null)

function Narrow() {
  const { lanes, shown, hero } = useLanes(true)
  const [silencing, setSilencing] = createSignal<Problem | null>(null)
  return (
    <Page
      testTag="day"
      title="The day"
      subtitle={reading() ? headerDay(clock(), now()) : null}
      actions={
        <Segmented
          testTag="range"
          compact
          options={[RANGES[1], RANGES[2]]}
          selected={range() === 2 ? 1 : 0}
          onSelect={(i: number) => setRange(i === 1 ? 2 : 1)}
        />
      }
      top={<Notice />}
    >
      <Show when={reading()} fallback={<Waiting what="the problems" />}>
        <Scroll weight={1} onRefresh={() => void load()}>
          <Show when={lanes().tracks.length} fallback={<None />}>
            <Column gap={16} padding={[16, 0, 32, 0]}>
              <Text role="display" padding={[0, 16]} testTag="lanes-hero">
                {hero()}
              </Text>
              <Column padding={[0, 16]}>
                <Timeline
                  testTag="lanes"
                  now
                  from={lanes().window.from}
                  to={lanes().window.to}
                  zone={clock().timezone}
                  tracks={lanes().tracks}
                  highlights={lanes().highlights}
                  selected={shown()?.problem.id}
                  onSelect={(id: string) => setPicked(id)}
                />
              </Column>
              <Show when={shown()}>
                {(c: Accessor<ProblemCard>) => (
                  <Column padding={[0, 16]}>
                    <Show
                      when={view().needs.some((n) => n.problem.id === c().problem.id)}
                      fallback={<Quieter card={c()} />}
                    >
                      <Need card={c()} onSilence={() => setSilencing(c().problem)} />
                    </Show>
                  </Column>
                )}
              </Show>
              <Show when={lanes().together}>
                {(t: Accessor<NonNullable<ReturnType<typeof lanes>['together']>>) => (
                  <Text role="small" tone="warning" padding={[0, 16]} testTag="together">
                    {togetherText(t(), clock())}
                  </Text>
                )}
              </Show>
            </Column>
          </Show>
        </Scroll>
      </Show>
      <SilenceSheet of={silencing()} onClose={() => setSilencing(null)} />
    </Page>
  )
}

/** The one picked, when it does not wait for anybody. */
function Quieter(props: { card: ProblemCard }) {
  const p = () => props.card.problem
  return (
    <Card testTag={`picked:${p().id}`} gap={4} onPress={() => openProblem(p().id)}>
      <Standing card={props.card} end={<Text role="codeSmall">{errorsText(props.card)}</Text>} />
      <Text role="strong" maxLines={2}>
        {p().title}
      </Text>
      <Text role="small" tone="secondary">
        {`${p().worker} · ${problemHero(props.card, clock(), now()).line}`}
      </Text>
    </Card>
  )
}

// ── On a wide window ────────────────────────────────────────────────────────

export function Lanes() {
  const { lanes, shown, hero } = useLanes(false)
  const [bar, setBar] = createSignal<{ range: Range; at: number } | null>(null)
  /** The bar picked; before that, the tallest. */
  const at = () => {
    const chosen = bar()
    if (chosen && chosen.range === range() && chosen.at < lanes().bars.length) return chosen.at
    const all = lanes().bars.map((b) => b.n)
    return all.lastIndexOf(Math.max(...all))
  }
  return (
    <Show when={lanes().tracks.length} fallback={<None />}>
      <Row weight={1} align="stretch" testTag="lanes-view">
        <Column weight={1}>
          <Text role="display" padding={[14, 20]} testTag="lanes-hero">
            {hero()}
          </Text>
          <Divider />
          <Timeline
            testTag="lanes"
            weight={1}
            now
            from={lanes().window.from}
            to={lanes().window.to}
            zone={clock().timezone}
            tracks={lanes().tracks}
            highlights={lanes().highlights}
            labelWidth={LABELS}
            selected={shown()?.problem.id}
            onSelect={(id: string) => setPicked(id)}
          />
          <Divider />
          <Row align="center">
            <Column width={LABELS} gap={2} padding={[10, 20]}>
              <Text role="strong" maxLines={1}>{`Errors per ${lanes().window.per}`}</Text>
              <Text role="small" tone="muted" maxLines={1} visible={view().silenced.length > 0}>
                Without the silenced
              </Text>
            </Column>
            <Column weight={1} gap={4} padding={[10, 0]}>
              <Chart
                testTag="load"
                kind="bar"
                height={56}
                min={0}
                series={lanes().bars.map((b) => b.n)}
                tones={lanes().bars.map((b) => b.tone)}
                labels={lanes().bars.map((b) => barTime(b, range(), clock()))}
                selected={at()}
                onSelect={(i: number) => setBar({ range: range(), at: i })}
              />
              <Row gap={10} testTag="load-says">
                <Text role="code">{barTime(lanes().bars[at()], range(), clock())}</Text>
                <Text role="small" tone="secondary" weight={1} maxLines={1}>
                  {barText(lanes().bars[at()])}
                </Text>
              </Row>
            </Column>
          </Row>
          <Divider />
          <Row gap={16} padding={[8, 20]} align="center">
            <Text role="small" tone={lanes().together ? 'warning' : 'muted'} weight={1} testTag="together">
              {hoursError()
                ? `The hours are missing: ${hoursError()}`
                : lanes().together
                  ? togetherText(lanes().together as NonNullable<ReturnType<typeof lanes>['together']>, clock())
                  : 'Nothing began together'}
            </Text>
            <Row gap={8} align="center" visible={view().silenced.length > 0}>
              <Text role="small">Silenced too</Text>
              <Switch testTag="silenced-too" checked={silenced()} onChange={setSilenced} />
            </Row>
          </Row>
        </Column>
        <Show when={shown()}>
          <Divider vertical />
          <Scroll width={332}>
            <Beside card={shown() as ProblemCard} lanes={lanes().cards} />
          </Scroll>
        </Show>
      </Row>
    </Show>
  )
}

/** The problem picked: how it stands, what to do, why, what came around it and what it said last. */
function Beside(props: { card: ProblemCard; lanes: readonly ProblemCard[] }) {
  const id = () => props.card.problem.id
  const subject = useSubject(id, (to) => setPicked(to))
  const [silencing, setSilencing] = createSignal<Problem | null>(null)
  const c = () => subject.card() ?? props.card
  const p = () => c().problem
  const brief = () => p().brief
  /** One explained by another says whose cause it is. */
  const head = () => view().with.find((w) => w.rows.some((r) => r.problem.id === id()))?.head ?? null
  const near = () => around(card(id()) ?? props.card, props.lanes)
  const last = () => subject.details()?.latest?.message ?? subject.details()?.message ?? ''
  return (
    <Column gap={20} padding={[16, 0, 24, 0]} testTag="beside">
      <Column gap={6} padding={[0, 16]}>
        <Standing
          card={c()}
          end={
            <Text role="small" tone="muted" maxLines={1}>
              {p().worker}
            </Text>
          }
        />
        <Text role="heading">{p().title}</Text>
        <Text role="small" tone="secondary">
          {`${problemHero(c(), clock(), now()).title}. ${problemHero(c(), clock(), now()).line}`}
        </Text>
        <Column padding={[6, 0, 0, 0]}>
          <Actions
            subject={subject}
            inline
            see={{
              text: !brief()
                ? 'See it'
                : c().found
                  ? brief()?.hasFix
                    ? 'See why and fix it'
                    : 'See why'
                  : 'See what it checked',
              first: !!brief() && isOpen(p()) && !isLooking(c()),
              run: () => openProblem(id()),
            }}
            onSilence={() => setSilencing(p())}
          />
        </Column>
      </Column>
      <Show when={brief() || head()}>
        <Section
          testTag="beside-why"
          title="WHY"
          aside={brief() ? SURE[brief()?.confidence ?? 'low'] : 'the agent says so'}
        >
          <Text>
            {brief()?.summary ??
              `It has the same cause as “${head()?.problem.title}”: ${firstSentence(head()?.problem.brief?.summary ?? '')}`}
          </Text>
        </Section>
      </Show>
      <Show when={near().length && p().status !== 'ignored'}>
        <Section testTag="around" title="AROUND IT" rows>
          <Column>
            <For each={near()}>
              {(r) => (
                <ProblemRow
                  card={r.card}
                  line={r.say}
                  onPress={() => setPicked(r.card.problem.id)}
                  testTag={`near:${r.card.problem.id}`}
                />
              )}
            </For>
          </Column>
        </Section>
      </Show>
      <Show when={last()}>
        <Section testTag="last-error" title="LAST ERROR">
          <CodeView text={last()} wrap selectable />
        </Section>
      </Show>
      <SilenceSheet of={silencing()} onClose={() => setSilencing(null)} />
    </Column>
  )
}
