/**
 * The Timeline: when everything lands. Of every project, a lane each with its
 * milestones, what is due next over them and what waits under; of one, a lane
 * for each milestone with its tickets as blocks, and the tickets of the one
 * picked under it. A phone has no room for an axis: there it is a line of
 * dates down the page.
 */

import {
  Avatar,
  Blocks,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  type Face,
  For,
  Icon,
  iii,
  type JSX,
  Match,
  Pin,
  Row,
  Scroll,
  Segmented,
  Sentence,
  Show,
  Spine,
  type SpineItem,
  Text,
  Tiles,
  type TilesLayout,
  Timeline,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { openTicket, showProject } from '../actions'
import { type Summary, zoneOfDays } from '../api'
import { SPANS, setSpan, setView, span } from '../choices'
import { dateOf } from '../days'
import { personOf } from '../derived'
import { plural } from '../format'
import { type Overview, PARTS, type Part, type Piece, type ProjectRow } from '../overview'
import {
  Bar,
  How,
  hueIn,
  Legend,
  nameOfPerson,
  PART_NAMES,
  Person,
  ProjectRing,
  Square,
  Title,
  WorkRow,
} from '../pieces'
import { blocksOf, currentOf, endWords, hueOfProject, milestoneHealth, needWords } from '../progress'
import { overview, pickedOf, pickMilestone, projectRow, subject, tried, when } from '../pulse'
import { boardRows, filters } from '../state'
import {
  awayWords,
  axisOf,
  axisOfProject,
  type Headline,
  headline,
  leftWords,
  milestoneTracks,
  milestoneWords,
  type Next,
  nextOf,
  projectHeadline,
  projectTracks,
} from '../timeline'
import { EDGE, isRoomy, isWide, room } from '../ui'
import { Agents, FirstMilestone, LandingOf, Waits } from './project'
import { FirstProject, NeedCard, NoneOfThem, needsInOrder, WithOverview, worksOf } from './pulse'

export const TimelineView = () => (
  <WithOverview
    every={
      <Show when={isWide()} fallback={<EveryDown />}>
        <Every />
      </Show>
    }
    one={
      <Show when={isWide()} fallback={<OneDown />}>
        <One />
      </Show>
    }
  />
)

const all = () => overview() as Overview
const working = () => all().working.length + all().left_out.working

const faceOf = (id: string): Face => ({
  name: nameOfPerson(id),
  icon: id === 'user' ? 'user-round' : 'bot',
  hue: personOf(id).hue,
})
/** Who is at work on a milestone of a project, or in it outside of any. */
const facesOf = (project: string, milestone: string | null): Face[] =>
  all()
    .working.filter((w) => w.project_id === project && w.milestone_id === milestone)
    .map((w) => faceOf(w.who))

function Head(props: { of: Headline; end?: JSX.Element }) {
  return (
    <Column gap={6}>
      <Text testTag="headline" role="display" size={isWide() ? 27 : 25} maxLines={3}>
        {props.of.title}
      </Text>
      <Sentence testTag="headline-more" role="body" parts={props.of.parts} />
      {props.end}
    </Column>
  )
}

/** Month or Quarter: at the end of the header, or under the headline where that has no room. */
export const SpanPicker = () => (
  <Segmented
    testTag="span"
    options={SPANS.map((s) => s.label)}
    selected={SPANS.findIndex((s) => s.id === span())}
    onSelect={(i: number) => SPANS[i] && setSpan(SPANS[i].id)}
  />
)

const openMilestone = (project: string, milestone: string) => {
  pickMilestone(project, milestone)
  showProject(project)
}

/** What a page of every project says when it has none to show. */
const NoProjects = () => (
  <Show when={!filters().projects.length} fallback={<NoneOfThem />}>
    <Column padding={EDGE}>
      <FirstProject />
    </Column>
  </Show>
)

// ── Every project, on an axis ───────────────────────────────────────────────

/** Milestones named over the lanes. */
const NEXT = 3
/** A window lower than this scrolls whole: the lanes would have nothing left. */
const TALL = 640

const headLayouts = (next: readonly string[]): TilesLayout[] => [
  { rows: [{ each: ['head'] }, { cells: next.map((id) => ({ tiles: [id] })) }] },
  { from: 1000, rows: [{ cells: [{ tiles: ['head'] }, ...next.map((id) => ({ width: 158, tiles: [id] }))] }] },
]

function Every() {
  const works = createMemo(() => worksOf(all()))
  const head = createMemo(() => headline(works(), working(), when()))
  const next = createMemo(() =>
    nextOf(works(), when())
      .filter((n) => n.day !== null)
      .slice(0, NEXT),
  )
  const axis = createMemo(() => axisOf(span(), when()))
  const tracks = createMemo(() => projectTracks(works().slice(0, 64), axis(), when(), facesOf))
  const tall = () => !iii.env.height || iii.env.height >= TALL
  const body = (grow: boolean) => (
    <>
      <Tiles
        ids={['head', ...next().map((n) => n.milestone.id)]}
        layouts={headLayouts(next().map((n) => n.milestone.id))}
      >
        <Head
          of={head()}
          end={
            <Show when={!isRoomy()}>
              <Row padding={[6, 0, 0, 0]}>
                <SpanPicker />
              </Row>
            </Show>
          }
        />
        <For each={next()}>{(n) => <NextTile next={n} />}</For>
      </Tiles>
      <Timeline
        testTag="lanes"
        weight={grow ? 1 : undefined}
        from={axis().from}
        to={axis().to}
        zone={zoneOfDays()}
        now
        nowLabel="Today"
        months
        tracks={tracks()}
        onSelect={(track: string, milestone: string | null) =>
          milestone && !milestone.startsWith('@') ? openMilestone(track, milestone) : showProject(track)
        }
      />
      <Foot />
    </>
  )
  return (
    <Show when={works().length} fallback={<NoProjects />}>
      <Show
        when={tall()}
        fallback={
          <Scroll testTag="timeline" weight={1}>
            <Column gap={14} padding={[8, EDGE, EDGE, EDGE]}>
              {body(false)}
            </Column>
          </Scroll>
        }
      >
        <Column testTag="timeline" weight={1} gap={14} padding={[8, EDGE, EDGE, EDGE]}>
          {body(true)}
        </Column>
      </Show>
    </Show>
  )
}

/** A milestone that is due next: how many days are left, how far it is and whether it lands in time. */
function NextTile(props: { next: Next }) {
  const m = () => props.next.milestone
  const left = () => leftWords(props.next.day as number, when().today)
  const health = () => milestoneHealth(m(), when())
  return (
    <Card
      testTag={`next-${m().id}`}
      gap={6}
      a11yLabel={`${left().filter(Boolean).join(' ')}: ${milestoneWords(m(), when())}, ${props.next.project.name}`}
      onPress={() => openMilestone(props.next.project.id, m().id)}
    >
      <Row gap={5} align="end">
        <Text role="display" size={28}>
          {left()[0]}
        </Text>
        <Text role="small" tone="muted">
          {left()[1]}
        </Text>
      </Row>
      <Text role="smallStrong" maxLines={1}>
        {m().name}
      </Text>
      <Bar counts={m().counts} hue={hueOfProject(props.next.project)} />
      <Text role="small" tone={health().tone} maxLines={1}>
        {health().text}
      </Text>
    </Card>
  )
}

/** What waits, under the lanes: gone when nothing does. */
function Foot() {
  const needs = createMemo(() => needsInOrder(all().for_you))
  const count = () => needs().length + all().left_out.for_you
  /** As many cards as there is room for beside the words. */
  const fit = () => Math.max(1, Math.min(4, Math.floor((room() - 252) / 236)))
  const shown = () => needs().slice(0, fit())
  return (
    <Show when={count()}>
      <Tiles
        ids={['count', ...shown().map((n) => n.ticket.id)]}
        layouts={[
          {
            rows: [{ cells: [{ width: 208, tiles: ['count'] }, ...shown().map((n) => ({ tiles: [n.ticket.id] }))] }],
          },
        ]}
      >
        <Column gap={10} padding={[2, 0, 0, 12]}>
          <Row gap={7}>
            <Icon name="hand" size={17} tone="attention" />
            <Text testTag="you-count" role="strong" tone="attention">
              {`${count()} for you`}
            </Text>
          </Row>
          <Row>
            <Button
              testTag="go-through"
              small
              kind="soft"
              a11yLabel={`Go through them: ${needWords(needs())}`}
              onPress={() => void openTicket(needs()[0].ticket.key)}
            >
              Go through them
            </Button>
          </Row>
        </Column>
        <For each={shown()}>{(n) => <NeedCard need={n} act />}</For>
      </Tiles>
    </Show>
  )
}

// ── One project, on an axis ─────────────────────────────────────────────────

const topLayouts = (waits: boolean): TilesLayout[] => {
  const you = waits ? ['you'] : []
  return [
    { rows: [{ each: ['ring', 'land'], min: 320 }, ...(waits ? [{ each: you }] : [])] },
    {
      from: 1100,
      rows: [
        {
          cells: [
            { width: 392, tiles: ['ring'] },
            { tiles: ['land'] },
            ...(waits ? [{ width: 352, tiles: ['you'] }] : []),
          ],
        },
      ],
    },
  ]
}

/** The milestone the page is about: the one picked, else the one it is at now. */
const useMilestone = (p: () => ProjectRow) => {
  const id = () => {
    const picked = pickedOf(p())
    return picked === undefined ? (currentOf(p())?.id ?? null) : picked
  }
  return { id, one: () => tried(p()).milestones.find((m) => m.id === id()) }
}

function One() {
  const p = createMemo(() => projectRow(subject()) as ProjectRow)
  const hue = () => hueOfProject(p())
  const { id, one } = useMilestone(p)
  const pick = (next: string | null) => pickMilestone(p().id, next)
  const axis = createMemo(() => axisOfProject(tried(p()).milestones, when()))
  const live = createMemo(() => new Map(all().working.map((w) => [w.ticket.id, faceOf(w.who)])))
  const tracks = createMemo(() => milestoneTracks(tried(p()), when(), (ticket) => live().get(ticket)))
  const waits = () => all().for_you.length > 0
  const keyOf = (ticket: string) =>
    p()
      .milestones.flatMap((m) => m.tickets ?? [])
      .find((t) => t.id === ticket)?.key
  return (
    <Show when={p()}>
      <Scroll testTag="timeline" weight={1}>
        <Column gap={16} padding={[4, EDGE, EDGE, EDGE]}>
          <Tiles testTag="project-time" ids={['ring', 'land', 'you']} layouts={topLayouts(waits())}>
            <Card>
              <Row gap={24} weight={1}>
                <ProjectRing project={p()} size={168} picked={id()} onPick={pick} detail={false} />
                <Column weight={1}>
                  <Legend counts={one()?.counts ?? p().counts} hue={hue()} />
                </Column>
              </Row>
            </Card>
            <Card gap={8}>
              <Agents project={p()} />
              <LandingOf project={p()} height={136} />
            </Card>
            <Waits rest={0} />
          </Tiles>
          <Show when={p().milestones.length} fallback={<FirstMilestone />}>
            <Timeline
              testTag="lanes"
              from={axis().from}
              to={axis().to}
              zone={zoneOfDays()}
              now
              nowLabel="Today"
              months
              tracks={tracks()}
              selected={id() ?? undefined}
              onSelect={(track: string, _: string | null, ticket?: string | null) => {
                const key = ticket && keyOf(ticket)
                if (key) void openTicket(key)
                else pick(track === id() ? null : track)
              }}
            />
          </Show>
          <Show when={one()}>
            <Picked project={p()} milestone={one() as never} />
          </Show>
        </Column>
      </Scroll>
    </Show>
  )
}

/** What a ticket of a milestone is at: who is on it, and what they do or ask. */
interface Told {
  who: string | null
  words: string
}

/** Told of the tickets on screen, from who works, what waits and the board. */
function useTold() {
  const work = createMemo(() => new Map(all().working.map((w) => [w.ticket.id, w])))
  const need = createMemo(() => new Map(all().for_you.map((n) => [n.ticket.id, n])))
  const rows = createMemo(() => new Map(boardRows().map((s): [string, Summary] => [s.id, s])))
  return (t: Piece): Told => {
    const [w, n] = [work().get(t.id), need().get(t.id)]
    const row = rows().get(t.id)
    return { who: w?.who || n?.ticket.assignee || row?.assignee || null, words: n?.ask ? n.title : (w?.doing ?? '') }
  }
}

const COLUMNS: readonly Part[] = ['todo', 'doing', 'review', 'done']
/** Tickets of a state before "and 3 more", and names of finished ones. */
const MOST = { card: 4, done: 8 }

type Milestones = ProjectRow['milestones'][number]

/** The tickets of the milestone picked, by state. */
function Picked(props: { project: ProjectRow; milestone: Milestones }) {
  const m = () => props.milestone
  const told = useTold()
  const hue = () => hueOfProject(props.project)
  const left = () => m().counts.total - m().counts.done
  const words = () => {
    const due = m().due === null || m().state === 'completed' ? '' : `due ${endWords(when(), m().due as number)}`
    return [left() ? `${left()} left` : '', due, milestoneHealth(m(), when()).text].filter(Boolean).join(', ')
  }
  const of = (part: Part) => (m().tickets ?? []).filter((t) => t.stage === part)
  const more = (n: number) => (
    <Show when={n > 0}>
      <Text testTag="more-of-it" role="small" tone="muted" onPress={() => setView('board')}>
        {`and ${n} more`}
      </Text>
    </Show>
  )
  const column = (part: Part) => (
    <Column testTag={`part-${part}`} gap={9}>
      <Row gap={7}>
        <Square hue={hue()} size={11} state={part} />
        <Title note={m().counts[part]}>{PART_NAMES[part]}</Title>
      </Row>
      <Show
        when={part === 'done'}
        fallback={
          <>
            <For each={of(part).slice(0, MOST.card)}>{(t) => <PieceCard piece={t} told={told(t)} />}</For>
            {more(m().counts[part] - Math.min(MOST.card, of(part).length))}
          </>
        }
      >
        <For each={of(part).slice(0, MOST.done)}>
          {(t) => (
            <Row gap={8}>
              <Icon name="check" size={14} tone="success" />
              <Text role="small" tone="secondary" weight={1} maxLines={1} onPress={() => void openTicket(t.key)}>
                {t.title}
              </Text>
            </Row>
          )}
        </For>
        {more(m().counts[part] - Math.min(MOST.done, of(part).length))}
      </Show>
    </Column>
  )
  return (
    <Column testTag="picked" gap={12}>
      <Row gap={10}>
        <Text role="strong" maxLines={1}>
          {m().name}
        </Text>
        <Text testTag="picked-words" role="small" tone="muted" weight={1} maxLines={1}>
          {words()}
        </Text>
        <Button testTag="open-board" small kind="soft" onPress={() => setView('board')}>
          Open on the board
        </Button>
      </Row>
      <Show
        when={m().counts.total}
        fallback={
          <Text role="small" tone="muted">
            No ticket is in it yet.
          </Text>
        }
      >
        <Tiles
          gap={16}
          ids={[...COLUMNS]}
          layouts={[
            { rows: [{ each: ['todo', 'doing'] }, { each: ['review', 'done'] }] },
            { from: 920, rows: [{ cells: COLUMNS.map((part) => ({ tiles: [part] })) }] },
          ]}
        >
          {COLUMNS.map(column)}
        </Tiles>
      </Show>
    </Column>
  )
}

function PieceCard(props: { piece: Piece; told: Told }) {
  const t = () => props.piece
  return (
    <Card
      testTag={`piece-${t().key}`}
      gap={6}
      tone={t().ask ? 'attention' : 'default'}
      onPress={() => void openTicket(t().key)}
    >
      <Text maxLines={2}>{t().title}</Text>
      <Row gap={8}>
        <Text role="idSmall" tone="muted">
          {t().key}
        </Text>
        <Text role="small" tone={t().ask ? 'attention' : 'muted'} weight={1} maxLines={1}>
          {props.told.words}
        </Text>
        <Show when={props.told.who}>{(who: () => string) => <Person id={who()} size={20} />}</Show>
      </Row>
    </Card>
  )
}

// ── Down the page, on a phone ───────────────────────────────────────────────

/** Milestones down the page before "Show more". */
const FIRST = 12
const STEP = 24

/** A row of the line, by its id: what is over, today, who works, what waits, then a milestone each. */
type Line = string

interface DownProps {
  head: Headline
  /** Of the open milestones, the first due first. */
  next: readonly Next[]
  over: readonly Next[]
  /** A last word under them all. */
  end?: JSX.Element
  card: (next: Next) => JSX.Element
}

function Down(props: DownProps) {
  const [past, setPast] = createSignal(false)
  const [work, setWork] = createSignal(false)
  const [rest, setRest] = createSignal(false)
  const [most, setMost] = createSignal(FIRST)
  const needs = createMemo(() => needsInOrder(all().for_you))
  const count = () => needs().length + all().left_out.for_you
  const shown = () => props.next.slice(0, most())
  const lines = createMemo(
    (): Line[] => [
      ...(props.over.length ? ['@over'] : []),
      '@now',
      ...(work() && all().working.length ? ['@work'] : []),
      ...(count() ? ['@you'] : []),
      ...shown().map((n) => n.milestone.id),
      ...(props.next.length > most() ? ['@more'] : []),
      ...(props.end ? ['@end'] : []),
    ],
    [],
    { equals: (a, b) => a.length === b.length && a.every((id, i) => id === b[i]) },
  )
  const byId = createMemo(() => new Map(props.next.map((n) => [n.milestone.id, n])))
  const item = (id: Line): SpineItem => {
    switch (id) {
      case '@over':
        return { mark: 'done' }
      case '@now':
        return { mark: 'now', label: 'Today' }
      case '@you':
        return { mark: 'ask', label: 'For you', tone: 'attention', detail: `1 of ${count()}` }
      case '@work':
      case '@more':
      case '@end':
        return { mark: 'dot' }
    }
    const day = byId().get(id)?.day ?? null
    if (day === null) return { mark: 'dot', label: 'No date' }
    return { mark: 'due', label: dateOf(day, when().today), detail: awayWords(day, when().today) }
  }
  const people = () => [...new Set(all().working.map((w) => w.who))].slice(0, 4)
  return (
    <Scroll testTag="timeline" weight={1}>
      <Column gap={16} padding={[12, EDGE, 24, EDGE]}>
        <Head of={props.head} />
        <Spine testTag="spine" items={lines().map(item)}>
          <For each={lines()}>
            {(id) => (
              <Choose fallback={<Show when={byId().get(id)}>{(n: () => Next) => props.card(n())}</Show>}>
                <Match when={id === '@over'}>
                  <Over over={props.over} open={past()} onOpen={() => setPast(!past())} />
                </Match>
                <Match when={id === '@now'}>
                  <Card
                    testTag="spine-working"
                    padding={[5, 10]}
                    onPress={working() ? () => setWork(!work()) : undefined}
                  >
                    <Row gap={8}>
                      <Text role="small" tone={working() ? 'default' : 'muted'}>
                        {working() ? `${working()} working` : 'Nobody at work'}
                      </Text>
                      <Row gap={2} visible={working() > 0}>
                        <For each={people()}>{(who) => <Avatar {...faceOf(who)} size={20} shape="circle" />}</For>
                      </Row>
                    </Row>
                  </Card>
                </Match>
                <Match when={id === '@work'}>
                  <Card testTag="work" gap={10}>
                    <For each={all().working}>{(w) => <WorkRow work={w} project={!subject()} />}</For>
                  </Card>
                </Match>
                <Match when={id === '@you'}>
                  <Column testTag="you" gap={8}>
                    <For each={rest() ? needs() : needs().slice(0, 1)}>
                      {(n) => <NeedCard need={n} plain={!!subject()} />}
                    </For>
                    <Show when={needs().length > 1 && !rest()}>
                      <Row padding={[2, 4]}>
                        <Text testTag="you-more" role="small" tone="secondary" onPress={() => setRest(true)}>
                          {`${needs().length - 1} more: ${needWords(needs().slice(1))}`}
                        </Text>
                      </Row>
                    </Show>
                  </Column>
                </Match>
                <Match when={id === '@more'}>
                  <Row>
                    <Button testTag="more-milestones" small kind="soft" onPress={() => setMost(most() + STEP)}>
                      {`${props.next.length - most()} more`}
                    </Button>
                  </Row>
                </Match>
                <Match when={id === '@end'}>{props.end}</Match>
              </Choose>
            )}
          </For>
        </Spine>
      </Column>
    </Scroll>
  )
}

/** What is over, folded to a line. */
function Over(props: { over: readonly Next[]; open: boolean; onOpen: () => void }) {
  const one = () => (props.over.length === 1 ? `: ${props.over[0].milestone.name}` : '')
  return (
    <Card testTag="spine-over" gap={10} onPress={props.onOpen}>
      <Row>
        <Text role="small" tone="secondary" weight={1} maxLines={1}>
          {`${props.over.length} done${one()}`}
        </Text>
        <Icon name="chevrons-up-down" size={14} tone="muted" />
      </Row>
      <Show when={props.open}>
        <For each={props.over}>
          {(n) => (
            <Row gap={8}>
              <Square hue={hueOfProject(n.project)} size={8} />
              <Text
                role="small"
                tone="default"
                weight={1}
                maxLines={1}
                onPress={() => openMilestone(n.project.id, n.milestone.id)}
              >
                {n.milestone.name}
              </Text>
              <Text role="small" tone="muted" maxLines={1}>
                {milestoneHealth(n.milestone, when()).text}
              </Text>
            </Row>
          )}
        </For>
      </Show>
    </Card>
  )
}

const overOf = (projects: readonly ProjectRow[]): Next[] =>
  projects
    .flatMap((project) =>
      project.milestones
        .filter((m) => m.state === 'completed')
        .map((milestone): Next => ({ project, milestone, day: null })),
    )
    .sort((a, b) => (b.milestone.completed_at ?? 0) - (a.milestone.completed_at ?? 0))

function EveryDown() {
  const works = createMemo(() => worksOf(all()))
  const bare = createMemo(() => works().filter((p) => !p.milestones.length))
  const bareWords = () =>
    bare().length === 1
      ? `${bare()[0].name} has no milestones yet`
      : `${plural(bare().length, 'project')} have no milestones yet: ${bare()
          .map((p) => p.name)
          .join(', ')}`
  return (
    <Show when={works().length} fallback={<NoProjects />}>
      <Down
        head={headline(works(), working(), when())}
        next={nextOf(works(), when())}
        over={overOf(works())}
        end={
          bare().length ? (
            <Card
              testTag="without-milestones"
              gap={2}
              onPress={bare().length === 1 ? () => showProject(bare()[0].id) : undefined}
            >
              <Text role="small" tone="default" maxLines={3}>
                {bareWords()}
              </Text>
              <Text role="small" tone="muted">
                Give it a first milestone and it gets a date.
              </Text>
            </Card>
          ) : undefined
        }
        card={(n) => <LineCard next={n} onPress={() => openMilestone(n.project.id, n.milestone.id)} />}
      />
    </Show>
  )
}

/** A milestone among those of every project: whose it is, how far, and whether it lands in time. */
function LineCard(props: { next: Next; onPress: () => void }) {
  const m = () => props.next.milestone
  const p = () => props.next.project
  return (
    <Card
      testTag={`ms-${m().id}`}
      gap={10}
      a11yLabel={`${milestoneWords(m(), when())}, ${p().name}`}
      onPress={props.onPress}
    >
      <Row gap={8}>
        <Square hue={hueOfProject(p())} />
        <Text role="strong" weight={1} maxLines={1}>
          {m().name}
        </Text>
        <Text role="small" tone="muted">{`${m().counts.done}/${m().counts.total}`}</Text>
      </Row>
      <Bar counts={m().counts} hue={hueOfProject(p())} />
      <Row gap={8}>
        <Text role="small" tone="muted" weight={1} maxLines={1}>
          {p().name}
        </Text>
        <How health={milestoneHealth(m(), when())} />
      </Row>
    </Card>
  )
}

function OneDown() {
  const p = createMemo(() => projectRow(subject()) as ProjectRow)
  const { id, one } = useMilestone(p)
  return (
    <Show when={p()}>
      <Down
        head={projectHeadline(p(), when())}
        next={nextOf([p()], when())}
        over={overOf([p()])}
        end={p().milestones.length ? undefined : <FirstMilestone />}
        card={(n) => (
          <StepCard
            next={n}
            open={one()?.id === n.milestone.id && pickedOf(p()) !== undefined}
            onPress={() =>
              pickMilestone(p().id, pickedOf(p()) !== undefined && id() === n.milestone.id ? null : n.milestone.id)
            }
          />
        )}
      />
    </Show>
  )
}

/** A milestone of the project: its tickets as blocks, and by name once it is picked. */
function StepCard(props: { next: Next; open: boolean; onPress: () => void }) {
  const m = () => props.next.milestone
  const hue = () => hueIn(props.next.project.id)
  const told = useTold()
  const health = () => {
    const now = milestoneHealth(m(), when())
    const late = (m().off_days ?? 0) > 0 && m().lands !== null
    return late ? { ...now, text: `Lands ${endWords(when(), m().lands as number)}, ${now.text}` } : now
  }
  const open = () => (m().tickets ?? []).filter((t) => t.stage !== 'done')
  const inOrder = () => PARTS.flatMap((part) => open().filter((t) => t.stage === part))
  return (
    <Card testTag={`ms-${m().id}`} gap={10} selected={props.open} onPress={props.onPress}>
      <Row gap={9}>
        <Pin n={m().n} hue={hue()} />
        <Text role="strong" weight={1} maxLines={1}>
          {m().name}
        </Text>
        <Text role="small" tone="muted">{`${m().counts.done}/${m().counts.total}`}</Text>
      </Row>
      <Show when={blocksOf(m())} fallback={<Bar counts={m().counts} hue={hue()} />}>
        {(items: () => NonNullable<ReturnType<typeof blocksOf>>) => (
          <Blocks label={milestoneWords(m(), when())} size="line" height={20} hue={hue()} items={items()} />
        )}
      </Show>
      <Row justify="end">
        <How health={health()} />
      </Row>
      <Show when={props.open}>
        <For each={inOrder().slice(0, FIRST)}>{(t) => <PieceCard piece={t} told={told(t)} />}</For>
        <Row>
          <Button testTag="open-board" small kind="soft" onPress={() => setView('board')}>
            Open on the board
          </Button>
        </Row>
      </Show>
    </Card>
  )
}
