/**
 * The Timeline: when everything lands. Of every project, a lane each with its
 * milestones, what is due next over them and what waits under; of one, a lane
 * for each milestone with its tickets as blocks, and the tickets of the one
 * picked under it. A phone has no room for an axis: there it is a line of
 * dates down the page.
 */

import {
  Avatar,
  Box,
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
  Sentence,
  Show,
  Spine,
  type SpineItem,
  Text,
  Tiles,
  type TilesLayout,
  Timeline,
  untrack,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { openTicket, showProject } from '../actions'
import { zoneOfDays } from '../api'
import { SPANS, setSpan, span } from '../choices'
import { dateOf } from '../days'
import { needOf, personOf, workOf } from '../derived'
import { plural, sameIds } from '../format'
import { header } from '../header'
import { showOnBoard } from '../milestones'
import { type Overview, PARTS, type Part, type Piece, type ProjectRow, type Working } from '../overview'
import {
  Bar,
  How,
  Legend,
  NeedCard,
  Needs,
  nameOfPerson,
  PART_NAMES,
  Person,
  ProjectRing,
  Square,
  Tickets,
  Title,
  WorkRow,
} from '../pieces'
import {
  currentOf,
  endWords,
  fitting,
  hueOfProject,
  milestoneHealth,
  milestoneSaid,
  milestoneWords,
  needWords,
} from '../progress'
import { overview, pickedOf, pickMilestone, projectRow, subject, tried, when } from '../pulse'
import { boardRows, filters, holderIcon } from '../state'
import { afterWords } from '../ties'
import {
  awayWords,
  axisOf,
  axisOfProject,
  type Headline,
  headline,
  leftWords,
  milestoneTracks,
  type Next,
  nextOf,
  projectHeadline,
  projectTracks,
} from '../timeline'
import { Choice, EDGE, isWide, Later, room } from '../ui'
import { Agents, FirstMilestone, LandingOf, Waits } from './project'
import { FirstProject, NoneOfThem, useNeeds, WithOverview, worksOf } from './pulse'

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

const faceOf = ({ who, owner }: Pick<Working, 'who' | 'owner'>): Face => ({
  name: nameOfPerson(who, owner),
  icon: who ? holderIcon(who) : 'bot',
  hue: personOf(who).hue,
})
/** Who is at work on a milestone of a project, or in it outside of any: put together once for all the lanes. */
function facesOf(): (project: string, milestone: string | null) => Face[] {
  const at = new Map<string, Face[]>()
  for (const w of all().working) {
    const key = `${w.project_id}/${w.milestone_id ?? ''}`
    at.set(key, [...(at.get(key) ?? []), faceOf(w)])
  }
  return (project, milestone) => at.get(`${project}/${milestone ?? ''}`) ?? []
}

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
export const SpanPicker = () => <Choice tag="span" of={SPANS} now={span()} onPick={setSpan} />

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
/** Lanes a Timeline draws (limits.maxTracks). */
const MOST_LANES = 64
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
  const tracks = createMemo(() => projectTracks(works().slice(0, MOST_LANES), axis(), when(), facesOf()))
  const more = () => works().length - MOST_LANES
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
            <Show when={!header().picker}>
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
      <Show when={more() > 0}>
        <Text testTag="more-lanes" role="small" tone="muted">
          {`${plural(more(), 'more project')} without a lane: choose one above to see it`}
        </Text>
      </Show>
      <Later>
        <Foot />
      </Later>
    </>
  )
  return (
    <Show when={works().length} fallback={<NoProjects />}>
      <Show
        when={tall()}
        fallback={
          <Scroll testTag="timeline" weight={1}>
            <Column gap={14} padding={[12, EDGE, EDGE, EDGE]}>
              {body(false)}
            </Column>
          </Scroll>
        }
      >
        <Column testTag="timeline" weight={1} gap={14} padding={[12, EDGE, EDGE, EDGE]}>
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
  const { needs, count } = useNeeds()
  /** As many cards as there is room for beside the words. */
  const fit = () => Math.max(1, Math.min(4, Math.floor((room() - 252) / 236)))
  const shown = () => needs().slice(0, fit())
  const width = () => (room() - EDGE * 2 - 208 - 12 * shown().length) / Math.max(1, shown().length) - 28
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
        <For each={shown()}>{(n) => <NeedCard need={n} act width={width()} />}</For>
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
  /** With a lane each, as many as a Timeline has. */
  const drawn = createMemo(() => ({ ...tried(p()), milestones: fitting(tried(p()).milestones, MOST_LANES) }))
  const more = () => p().milestones.length - drawn().milestones.length
  const axis = createMemo(() => axisOfProject(drawn().milestones, when()))
  const live = createMemo(() => new Map(all().working.map((w) => [w.ticket.id, faceOf(w)])))
  const tracks = createMemo(() => milestoneTracks(drawn(), when(), (ticket) => live().get(ticket)))
  const waits = () => all().for_you.length > 0
  const keyOf = (ticket: string) =>
    p()
      .milestones.flatMap((m) => m.tickets ?? [])
      .find((t) => t.id === ticket)?.key
  return (
    <Show when={p()}>
      <Scroll testTag="timeline" weight={1}>
        <Column gap={16} padding={[12, EDGE, EDGE, EDGE]}>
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
            <Waits first={1} />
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
            <Show when={more() > 0}>
              <Text testTag="more-lanes" role="small" tone="muted">
                {`${plural(more(), 'more milestone')} without a lane`}
              </Text>
            </Show>
          </Show>
          <Later>
            <Show when={one()}>
              <Picked project={p()} milestone={one() as never} />
            </Show>
          </Later>
        </Column>
      </Scroll>
    </Show>
  )
}

/** What a ticket of a milestone is at: who is on it, and what they do or ask, or what it comes after. */
interface Told {
  who: { id: string; owner?: string | null } | null
  words: string
}

const toldOf = (t: Piece): Told => {
  const [work, need] = [workOf(t.id), needOf(t.id)]
  const row = boardRows().find((s) => s.id === t.id)
  // The overview lists only so many of those who wait or work: the piece knows it is one.
  const calm = t.ask || t.live || need || work ? '' : afterWords((row ?? t).after)
  return {
    who: work?.who
      ? { id: work.who, owner: work.owner }
      : row?.assignee
        ? { id: row.assignee, owner: row.assignee_owner }
        : need?.ticket.assignee
          ? { id: need.ticket.assignee }
          : null,
    words: need?.ask ? need.title : (work?.doing ?? calm),
  }
}

const COLUMNS: readonly Part[] = ['todo', 'doing', 'review', 'done']
/** Tickets of a state before "and 3 more", and names of finished ones. */
const MOST = { card: 4, done: 8 }

type Milestones = ProjectRow['milestones'][number]

/** Finished tickets, by name. */
const Finished = (props: { tickets: readonly Piece[]; tall?: boolean }) => (
  <Column gap={0}>
    <For each={props.tickets}>
      {(t) => (
        <Row gap={8}>
          <Icon name="check" size={14} tone="success" />
          <Text
            role="small"
            tone="secondary"
            weight={1}
            maxLines={1}
            padding={[props.tall ? 12 : 4.5, 0]}
            onPress={() => void openTicket(t.key)}
          >
            {t.title}
          </Text>
        </Row>
      )}
    </For>
  </Column>
)

/** Tickets there was no room for: the board has them all. */
const MoreOfIt = (props: { n: number; onPress: () => void }) => (
  <Show when={props.n > 0}>
    <Text testTag="more-of-it" role="small" tone="muted" padding={[8, 0]} onPress={props.onPress}>
      {`and ${props.n} more`}
    </Text>
  </Show>
)

/** The tickets of the milestone picked, by state. */
function Picked(props: { project: ProjectRow; milestone: Milestones }) {
  const m = () => props.milestone
  const hue = () => hueOfProject(props.project)
  const left = () => m().counts.total - m().counts.done
  const words = () => {
    const due = m().due === null || m().state === 'completed' ? '' : `due ${endWords(when(), m().due as number)}`
    return [left() ? `${left()} left` : '', due, milestoneHealth(m(), when()).text].filter(Boolean).join(', ')
  }
  const of = (part: Part) => (m().tickets ?? []).filter((t) => t.stage === part)
  const toBoard = () => showOnBoard(props.project.id, m().id)
  const more = (n: number) => <MoreOfIt n={n} onPress={toBoard} />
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
            <For each={of(part).slice(0, MOST.card)}>{(t) => <PieceCard piece={t} />}</For>
            {more(m().counts[part] - Math.min(MOST.card, of(part).length))}
          </>
        }
      >
        <Finished tickets={of(part).slice(0, MOST.done)} />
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
        <Button testTag="open-board" small kind="soft" onPress={toBoard}>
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

function PieceCard(props: { piece: Piece }) {
  const t = () => props.piece
  const told = createMemo(() => toldOf(t()))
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
          {told().words}
        </Text>
        <Show when={told().who}>{(who: () => NonNullable<Told['who']>) => <Person {...who()} size={20} />}</Show>
      </Row>
    </Card>
  )
}

// ── Down the page, on a phone ───────────────────────────────────────────────

/** Milestones down the page before "Show more". */
const FIRST = 12
const STEP = 24

/** The faces of who works now, and how much of one is over the one before it. */
const FACE = 20
const LAP = 4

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
  /** A milestone that is over was touched, and which one is picked: its tickets are under it. */
  onOver: (next: Next) => void
  picked?: string | null
}

function Down(props: DownProps) {
  // Open when the one picked is in there: somewhere else, or by a widget.
  const [past, setPast] = createSignal(untrack(() => props.over.some((n) => n.milestone.id === props.picked)))
  const [work, setWork] = createSignal(false)
  const [most, setMost] = createSignal(FIRST)
  const { needs, count } = useNeeds()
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
    { equals: sameIds },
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
  /** One of each: two people can have an agent of the same name. */
  const people = () => [...new Map(all().working.map((w) => [`${w.who}@${w.owner ?? ''}`, w])).values()].slice(0, 4)
  return (
    <Scroll testTag="timeline" weight={1}>
      <Column gap={16} padding={[12, EDGE, 24, EDGE]}>
        <Head of={props.head} />
        <Spine testTag="spine" items={lines().map(item)}>
          <For each={lines()}>
            {(id) => (
              <Choose
                fallback={
                  <Later>
                    <Show when={byId().get(id)}>{(n: () => Next) => props.card(n())}</Show>
                  </Later>
                }
              >
                <Match when={id === '@over'}>
                  <Over
                    over={props.over}
                    open={past()}
                    picked={props.picked}
                    onOpen={() => setPast(!past())}
                    onPick={props.onOver}
                  />
                </Match>
                <Match when={id === '@now'}>
                  <Card
                    testTag="spine-working"
                    padding={[5, 10]}
                    onPress={working() ? () => setWork(!work()) : undefined}
                  >
                    {/* Not stretched, or the card is as wide as the page and hides the word Today and its line. */}
                    <Row testTag="at-work" gap={8} alignSelf="start">
                      <Text role="small" tone={working() ? 'default' : 'muted'} maxLines={1}>
                        {working() ? `${working()} working` : 'Nobody at work'}
                      </Text>
                      <Box visible={working() > 0}>
                        <For each={people()}>
                          {(who, i) => (
                            <Column padding={[0, 0, 0, i() * (FACE - LAP)]}>
                              <Avatar {...faceOf(who)} size={FACE} shape="circle" />
                            </Column>
                          )}
                        </For>
                      </Box>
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
                    <Needs needs={needs()} plain={!!subject()} width={room() - EDGE * 2 - 96 - 28} />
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
function Over(props: {
  over: readonly Next[]
  open: boolean
  picked?: string | null
  onOpen: () => void
  onPick: (next: Next) => void
}) {
  const one = () => (props.over.length === 1 ? `: ${props.over[0].milestone.name}` : '')
  const toBoard = (n: Next) => showOnBoard(n.project.id, n.milestone.id)
  /** Its tickets with room for them: what is open again, then what was done. */
  const open = (m: Milestones) => (m.tickets ?? []).filter((t) => t.stage !== 'done').slice(0, MOST.card)
  const done = (m: Milestones) => (m.tickets ?? []).filter((t) => t.stage === 'done').slice(0, MOST.done)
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
            <>
              <Row gap={8}>
                <Square hue={hueOfProject(n.project)} size={8} />
                <Text
                  testTag={`over-${n.milestone.id}`}
                  role={props.picked === n.milestone.id ? 'smallStrong' : 'small'}
                  tone="default"
                  weight={1}
                  maxLines={1}
                  padding={[8, 0]}
                  onPress={() => props.onPick(n)}
                >
                  {n.milestone.name}
                </Text>
                <Text role="small" tone="muted" maxLines={1}>
                  {milestoneHealth(n.milestone, when()).text}
                </Text>
              </Row>
              <Show when={props.picked === n.milestone.id}>
                <Column testTag="over-picked" gap={6}>
                  <For each={open(n.milestone)}>{(t) => <PieceCard piece={t} />}</For>
                  <Finished tickets={done(n.milestone)} tall />
                  <MoreOfIt
                    n={n.milestone.counts.total - open(n.milestone).length - done(n.milestone).length}
                    onPress={() => toBoard(n)}
                  />
                  <Row>
                    <Button testTag="open-board" small kind="soft" onPress={() => toBoard(n)}>
                      Open on the board
                    </Button>
                  </Row>
                </Column>
              </Show>
            </>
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
        onOver={(n) => openMilestone(n.project.id, n.milestone.id)}
        card={(n) => <LineCard next={n} onPress={() => openMilestone(n.project.id, n.milestone.id)} />}
      />
    </Show>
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
        picked={pickedOf(p())}
        onOver={(n) => pickMilestone(p().id, pickedOf(p()) === n.milestone.id ? null : n.milestone.id)}
        end={p().milestones.length ? undefined : <FirstMilestone />}
        card={(n) => (
          <LineCard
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

/**
 * A milestone on a phone's line: how far it is, and whether it lands in time. Among those of every project, whose it is;
 * in its own (`open` is said), its tickets as blocks, and by name once it is picked.
 */
function LineCard(props: { next: Next; open?: boolean; onPress: () => void }) {
  const m = () => props.next.milestone
  const p = () => props.next.project
  const hue = () => hueOfProject(p())
  const own = () => props.open !== undefined
  const health = () => {
    const { health: now, lands } = milestoneSaid(m(), when())
    return own() && lands && (m().off_days ?? 0) > 0 ? { ...now, text: `${lands}, ${now.text}` } : now
  }
  const left = () => PARTS.flatMap((part) => (m().tickets ?? []).filter((t) => t.stage === part && part !== 'done'))
  return (
    <Card
      testTag={`ms-${m().id}`}
      gap={10}
      selected={props.open}
      a11yLabel={own() ? undefined : `${milestoneWords(m(), when())}, ${p().name}`}
      onPress={props.onPress}
    >
      <Row gap={9}>
        <Show when={own()} fallback={<Square hue={hue()} />}>
          <Pin n={m().n} hue={hue()} />
        </Show>
        <Text role="strong" weight={1} maxLines={1}>
          {m().name}
        </Text>
        <Text role="small" tone="muted">{`${m().counts.done}/${m().counts.total}`}</Text>
      </Row>
      <Show when={own()} fallback={<Bar counts={m().counts} hue={hue()} />}>
        <Tickets milestone={m()} hue={hue()} height={20} />
      </Show>
      <Row gap={8}>
        <Text role="small" tone="muted" weight={1} maxLines={1}>
          {own() ? '' : p().name}
        </Text>
        <How health={health()} />
      </Row>
      <Show when={props.open}>
        <For each={left().slice(0, FIRST)}>{(t) => <PieceCard piece={t} />}</For>
        <Row>
          <Button testTag="open-board" small kind="soft" onPress={() => showOnBoard(p().id, m().id)}>
            Open on the board
          </Button>
        </Row>
      </Show>
    </Card>
  )
}
