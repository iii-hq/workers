/**
 * Pulse of one project: how much is done and in which milestone, whether it
 * lands in time and what more agents would change, what waits in it, who
 * works on it and what happened.
 */

import {
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  For,
  Row,
  Sentence,
  type SentencePart,
  Show,
  Spinner,
  Text,
  Tiles,
  type TilesLayout,
} from '@iii-dev/native-ui'
import { letMoreWork } from '../actions'
import type { Overview, ProjectRow } from '../overview'
import { Landing, Legend, MilestoneCard, nameOfPerson, ProjectRing, Since, Title } from '../pieces'
import { curveOf, didWords, endWords, hueOfProject, needWords, offWords, paceWords } from '../progress'
import {
  changing,
  endTrial,
  overview,
  pickedOf,
  pickMilestone,
  projectRow,
  subject,
  trialOf,
  tried,
  tryAgents,
  when,
} from '../pulse'
import { online } from '../state'
import { EDGE, isWide } from '../ui'
import { NeedCard, needsInOrder, openNews, WorkingNow } from './pulse'

const layouts = (milestones: readonly string[], you: boolean): TilesLayout[] => {
  const waits = you ? ['you'] : []
  const stacked = ['progress', ...waits, ...milestones, 'land', 'work', 'news']
  return [
    { rows: [{ cells: [{ tiles: stacked }] }] },
    {
      from: 720,
      rows: [{ cells: [{ tiles: ['progress', ...waits, 'work'] }, { tiles: [...milestones, 'land', 'news'] }] }],
    },
    {
      from: 1100,
      rows: [
        {
          grow: true,
          cells: [
            { width: 392, tiles: ['progress'], grow: 'progress' },
            { tiles: [...milestones, 'land'], grow: 'land' },
            { width: 352, tiles: [...waits, 'work', 'news'], grow: 'news' },
          ],
        },
      ],
    },
  ]
}

export function ProjectPulse() {
  const p = createMemo(() => projectRow(subject()) as ProjectRow)
  const o = () => overview() as Overview
  const hue = () => hueOfProject(p())
  const picked = () => pickedOf(p()) ?? null
  const setPicked = (id: string | null) => pickMilestone(p().id, id)
  const ids = createMemo(() => p()?.milestones.map((m) => m.id) ?? [], [], {
    equals: (a, b) => a.length === b.length && a.every((id, i) => id === b[i]),
  })
  const names = () => (ids().length ? ids() : ['none'])
  const of = (id: string) => p() && tried(p()).milestones.find((m) => m.id === id)
  const waits = () => o().for_you.length > 0
  return (
    <Show when={p()}>
      <Column weight={1} padding={[isWide() ? 4 : 12, EDGE, EDGE, EDGE]}>
        <Tiles
          testTag="project-pulse"
          weight={1}
          ids={['progress', ...names(), 'land', 'you', 'work', 'news']}
          layouts={layouts(names(), waits())}
        >
          <Progress project={p()} picked={picked()} onPick={setPicked} />
          <For each={ids()} fallback={<FirstMilestone />}>
            {(id) => (
              <Show when={of(id)}>
                <MilestoneCard
                  milestone={of(id) as never}
                  hue={hue()}
                  roomy={isWide()}
                  selected={picked() === id}
                  onPress={() => setPicked(picked() === id ? null : id)}
                />
              </Show>
            )}
          </For>
          <WillItLand project={p()} />
          <Waits />
          <WorkingNow />
          <News />
        </Tiles>
      </Column>
    </Show>
  )
}

export const FirstMilestone = () => (
  <Card testTag="first-milestone" gap={6}>
    <Text role="strong">Give it a first milestone and it gets a date</Text>
    <Text role="small" tone="secondary">
      A milestone is a few tickets that make one thing true, and the day it should be.
    </Text>
  </Card>
)

function Progress(props: { project: ProjectRow; picked: string | null; onPick: (id: string | null) => void }) {
  const p = () => props.project
  const hue = () => hueOfProject(p())
  const ring = (size: number) => <ProjectRing project={p()} size={size} picked={props.picked} onPick={props.onPick} />
  const counts = () => p().milestones.find((m) => m.id === props.picked)?.counts ?? p().counts
  return (
    <Show
      when={isWide()}
      fallback={
        <Column testTag="progress" gap={16}>
          <Row gap={18}>
            {ring(180)}
            <Column weight={1}>
              <Legend counts={counts()} hue={hue()} />
            </Column>
          </Row>
          <Agents project={p()} />
        </Column>
      }
    >
      <Card testTag="progress" gap={16}>
        <Title>Progress</Title>
        <Column align="center">{ring(285)}</Column>
        <Legend counts={counts()} hue={hue()} two />
        <Row>
          <Text role="smallStrong" weight={1}>
            Done each week
          </Text>
          <Text role="small" tone="muted">
            {p().pace === null ? '' : paceWords(p().pace as number)}
          </Text>
        </Row>
        <Chart
          testTag="weeks"
          kind="bar"
          height={170}
          a11yLabel="Tickets done in each of the last 8 weeks"
          series={p().weeks}
          hues={[hue()]}
          tones={hue() === 'none' ? p().weeks.map(() => 'muted' as const) : undefined}
          highlight={Math.max(0, p().weeks.length - 1)}
          zeros
          values
        />
        <Agents project={p()} />
      </Card>
    </Show>
  )
}

// ── More agents, or fewer ───────────────────────────────────────────────────

/** `it lands on Jan 9, 4 days late.`, or why it has no date: from the state the worker gave. */
export function landingWords(p: ProjectRow, known: boolean): SentencePart[] {
  const { state } = p
  if (p.lands && state.code !== 'done') {
    const off = state.code === 'late' ? state.days : state.code === 'early' ? -state.days : 0
    const compared = state.code === 'late' || state.code === 'early' || state.code === 'on_time'
    return [
      'it lands on',
      { text: endWords(when(), p.lands.at), ...(known ? {} : { tone: 'muted' as const }) },
      ...(compared
        ? [
            ',',
            {
              text: offWords(off),
              tone: !known ? ('muted' as const) : off > 0 ? ('attention' as const) : ('success' as const),
            },
          ]
        : []),
      '.',
    ]
  }
  switch (state.code) {
    case 'done':
      return ['every ticket is done.']
    case 'quiet':
      return ['nothing changed for', { text: `${state.quiet_days} days` }, ', so it has no date.']
  }
  if (!p.counts.total) return ['it has no tickets yet.']
  if (state.why === 'no_pace') return ['nothing was done lately, so it has no date yet.']
  return ['it has no date yet.']
}

const capital = (parts: SentencePart[]): SentencePart[] => {
  const [first, ...rest] = parts
  return typeof first === 'string' ? [first.charAt(0).toUpperCase() + first.slice(1), ...rest] : parts
}

/** With 4 agents it lands on Jan 9: the signs try another number, the button makes it so. */
export function Agents(props: { project: ProjectRow }) {
  const p = () => props.project
  const trial = () => trialOf(p().id)
  const agents = () => trial()?.agents ?? (p().limit as number)
  // Until the worker has said what that many come to, what it said last is on its way out.
  const known = () => !trial() || !!trial()?.change
  const parts = (): SentencePart[] =>
    p().limit === null || p().state.code === 'done'
      ? capital(landingWords(p(), true))
      : [
          'With',
          {
            id: 'agents',
            text: agents() === 1 ? '1 agent' : `${agents()} agents`,
            label: 'Agents at work at once',
            step: true,
            min: agents() <= 1 || !online(),
            max: agents() >= 99 || !online(),
          },
          ...landingWords(tried(p()), known()),
        ]
  return (
    <Column gap={10}>
      <Sentence
        testTag="say"
        role="strong"
        parts={parts()}
        onChange={(_: string, by: number) => tryAgents(p().id, agents() + by, p().limit as number)}
      />
      <Show when={trial()?.refused}>
        {(why: () => string) => (
          <Text testTag="agents-refused" role="small" tone="danger">
            {why()}
          </Text>
        )}
      </Show>
      <Show when={trial()}>
        <Row gap={8} wrap>
          <Button
            testTag="let-agents"
            small
            kind="primary"
            enabled={!!trial()?.change && online()}
            loading={changing()}
            onPress={() => void letMoreWork(p())}
          >
            {agents() === 1 ? 'Let 1 agent work' : `Let ${agents()} agents work at once`}
          </Button>
          <Button testTag="keep-agents" small kind="ghost" enabled={!changing()} onPress={endTrial}>
            {`Keep ${p().limit}`}
          </Button>
        </Row>
      </Show>
      <Text testTag="no-rule" role="small" tone="muted" visible={p().limit === null && p().state.code !== 'done'}>
        No dispatch rule names this project, so nothing starts agents on it by itself.
      </Text>
    </Column>
  )
}

/** The line to the day it lands, or what draws it. */
export function LandingOf(props: { project: ProjectRow; height: number }) {
  const p = () => props.project
  const row = () => tried(p())
  const burn = () => trialOf(p().id)?.answer?.burn ?? overview()?.burn ?? null
  const curve = createMemo(() => {
    const b = burn()
    return b && curveOf(b, p().due, when())
  })
  return (
    <Show
      when={curve() && p().counts.total}
      fallback={
        <Show
          when={!overview()?.partial}
          fallback={
            <Column height={props.height} justify="center">
              <Spinner />
            </Column>
          }
        >
          <Text role="small" tone="muted">
            Tickets draw this line as they are done.
          </Text>
        </Show>
      }
    >
      <Landing
        curve={curve() as never}
        project={row()}
        due={p().due}
        lands={row().lands?.at ?? null}
        height={props.height}
      />
    </Show>
  )
}

const WillItLand = (props: { project: ProjectRow }) => (
  <Card testTag="land" gap={8}>
    <Title>{props.project.state.code === 'done' ? 'How it went' : 'Will it land?'}</Title>
    <LandingOf project={props.project} height={200} />
  </Card>
)

// ── What waits and what happened ────────────────────────────────────────────

const REST = 3

/** What waits in the project: the first thing, `rest` more, and the others behind a touch. */
export function Waits(props: { rest?: number }) {
  const o = () => overview() as Overview
  const needs = createMemo(() => needsInOrder(o().for_you))
  const [all, setAll] = createSignal(false)
  const shown = () => needs().slice(0, all() ? undefined : 1 + (props.rest ?? REST))
  const count = () => needs().length + o().left_out.for_you
  const body = () => (
    <>
      <For each={shown()}>{(n) => <NeedCard need={n} plain={isWide()} />}</For>
      <Show when={needs().length > shown().length}>
        <Row>
          <Button testTag="you-all" small kind="soft" onPress={() => setAll(true)}>
            {`${needs().length - shown().length} more: ${needWords(needs().slice(shown().length))}`}
          </Button>
        </Row>
      </Show>
    </>
  )
  return (
    <Show
      when={isWide()}
      fallback={
        <Column testTag="you" gap={8}>
          {body()}
        </Column>
      }
    >
      <Card testTag="you" gap={8}>
        <Title note={count() || undefined}>For you</Title>
        {body()}
      </Card>
    </Show>
  )
}

const NEWS = 4

function News() {
  const news = () => (overview() as Overview).recent.slice(0, NEWS)
  return (
    <Card testTag="news" gap={12}>
      <Title>Just now</Title>
      <For
        each={news()}
        fallback={
          <Text role="small" tone="muted">
            Nothing happened yet.
          </Text>
        }
      >
        {(n) => (
          <Row gap={8}>
            <Column gap={0} weight={1}>
              <Text role="small" tone="default" maxLines={1} onPress={() => openNews(n)}>
                {n.ticket?.title ?? n.milestone?.name ?? ''}
              </Text>
              <Text role="small" tone="muted" maxLines={1}>
                {didWords(n, nameOfPerson(n.who), true)}
              </Text>
            </Column>
            <Since at={n.at} />
          </Row>
        )}
      </For>
    </Card>
  )
}
