/**
 * Pulse: what waits for the person, who works, how each project goes and what
 * happened, on one screen; and the same of one project (project.tsx). All of
 * it is one answer of the worker, read again after what the bus says.
 */

import {
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  For,
  HeatGrid,
  Icon,
  IconButton,
  type JSX,
  Match,
  Row,
  Show,
  Text,
  Tiles,
  type TilesLayout,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { newProject, openTicket, showProject } from '../actions'
import { setView } from '../choices'
import { dateOf, WEEKDAYS, weekdayOf } from '../days'
import { plural } from '../format'
import type { Need, Overview, ProjectRow, Recent } from '../overview'
import {
  AskCard,
  How,
  hueIn,
  Loading,
  nameOfPerson,
  Person,
  ProjectRing,
  Since,
  Square,
  Title,
  WaitCard,
  WorkRow,
} from '../pieces'
import {
  currentOf,
  didWords,
  endWords,
  hueOfProject,
  levels,
  milestoneHealth,
  needWords,
  projectHealth,
  weekWords,
} from '../progress'
import { older, overview, projectRow, subject, when } from '../pulse'
import { filters, online } from '../state'
import { EDGE, isWide } from '../ui'
import { ProjectPulse } from './project'

/** What the view stands on: the answer, or why there is none. */
export function WithOverview(props: { every: JSX.Element; one: JSX.Element }) {
  return (
    <Choose fallback={<Loading />}>
      <Match when={older()}>
        <EmptyState
          testTag="older-worker"
          icon="refresh-cw"
          title="Update the kanban worker to see this"
          description="The one on this engine doesn't know milestones and dates yet. Board and List work as before."
          actions={
            <Button testTag="to-board" small onPress={() => setView('board')}>
              Open the board
            </Button>
          }
        />
      </Match>
      <Match when={subject() === null}>
        <EmptyState
          testTag="no-project"
          icon="folder"
          title="These tickets have no project"
          description="A project has milestones, a date and a pace. Board and List show what has none."
          actions={
            <Button testTag="to-list" small onPress={() => setView('list')}>
              Open the list
            </Button>
          }
        />
      </Match>
      <Match when={overview() && subject()}>{props.one}</Match>
      <Match when={overview()}>{props.every}</Match>
    </Choose>
  )
}

export const Pulse = () => <WithOverview every={<Every />} one={<ProjectPulse />} />

/** The projects on screen: the work, not the agents' own runs; the chosen ones when several are. */
export const worksOf = (o: Overview): ProjectRow[] => {
  const only = filters().projects
  return o.projects.filter((p) => (only.length ? only.includes(p.id) : !p.run))
}

/** Tiles at most, with the four others of the page (limits.maxTiles). */
const MOST = 56

const layouts = (ids: readonly string[], more: readonly string[]): TilesLayout[] => [
  {
    rows: [
      { each: ['you'], min: 280 },
      { each: ids, min: 150 },
      ...(more.length ? [{ each: more, min: 280 }] : []),
      { each: ['work', 'news', 'week'], min: 280 },
    ],
  },
  {
    from: 640,
    rows: [
      { each: ['you'] },
      { each: ids, min: 220 },
      ...(more.length ? [{ each: more, min: 280 }] : []),
      { cells: [{ tiles: ['work'] }, { tiles: ['news'] }] },
      { each: ['week'] },
    ],
  },
  {
    from: 1000,
    rows: [
      {
        cells: [
          { w: 0.575, tiles: ['you'] },
          { w: 0.425, tiles: ['work'] },
        ],
        height: 236,
      },
      { each: ids, min: 190, grow: true },
      ...(more.length ? [{ each: more, min: 280 }] : []),
      {
        cells: [
          { w: 0.575, tiles: ['news'] },
          { w: 0.425, tiles: ['week'] },
        ],
        height: 206,
      },
    ],
  },
]

function Every() {
  const o = () => overview() as Overview
  const works = createMemo(() => worksOf(o()))
  // The same words while the projects are: a tile stays as it is when another one changes.
  const ids = createMemo(
    () =>
      works()
        .slice(0, MOST)
        .map((p) => p.id),
    [],
    { equals: (a, b) => a.length === b.length && a.every((id, i) => id === b[i]) },
  )
  const more = () => works().length - ids().length
  const first = () => (ids().length ? ids() : ['none'])
  return (
    <Show when={works().length || o().for_you.length || !filters().projects.length} fallback={<NoneOfThem />}>
      <Column weight={1} padding={[isWide() ? 4 : 12, EDGE, EDGE, EDGE]}>
        <Tiles
          testTag="pulse"
          weight={1}
          ids={['you', 'work', ...first(), ...(more() > 0 ? ['more'] : []), 'news', 'week']}
          layouts={layouts(first(), more() > 0 ? ['more'] : [])}
        >
          <ForYou />
          <WorkingNow project />
          <For each={ids()} fallback={<FirstProject />}>
            {(id) => <ProjectTile id={id} />}
          </For>
          <Show when={more() > 0}>
            <Card gap={4} onPress={() => setView('list')}>
              <Text role="smallStrong">{`${plural(more(), 'more project')}`}</Text>
              <Text role="small" tone="muted">
                Choose one at the top of the page
              </Text>
            </Card>
          </Show>
          <JustNow />
          <Week />
        </Tiles>
      </Column>
    </Show>
  )
}

export const NoneOfThem = () => (
  <EmptyState
    testTag="none-of-them"
    icon="folder"
    title="These projects are gone"
    description="They were archived, or deleted."
    actions={
      <Button testTag="all-projects" small onPress={() => showProject(null)}>
        Show all projects
      </Button>
    }
  />
)

export const FirstProject = () => (
  <Card testTag="first-project" gap={10}>
    <Text role="strong">No project yet</Text>
    <Text role="small" tone="secondary">
      A project gathers tickets in milestones, and gets a pace and a date from them.
    </Text>
    <Row>
      <Button
        testTag="new-first-project"
        small
        kind="primary"
        icon="plus"
        enabled={online()}
        onPress={() => void newProject()}
      >
        New project
      </Button>
    </Row>
  </Card>
)

// ── For you ─────────────────────────────────────────────────────────────────

/** Things that wait beside the first one, before "Show all". */
const REST = 3

/** What waits, the question first: the one thing here that can be done right away. */
export function needsInOrder(needs: readonly Need[]): Need[] {
  const ask = needs.find((n) => n.kind === 'ask' && !n.more && n.ask?.items[0].options.length) ?? needs[0]
  return ask ? [ask, ...needs.filter((n) => n !== ask)] : []
}

function ForYou() {
  const o = () => overview() as Overview
  const needs = createMemo(() => needsInOrder(o().for_you))
  const count = () => needs().length + o().left_out.for_you
  const [all, setAll] = createSignal(false)
  const rest = () => needs().slice(1, all() ? undefined : 1 + REST)
  const hidden = () => needs().length - 1 - rest().length
  /** Rows of three: with one card more they don't get narrower. */
  const rows = () =>
    Array.from({ length: Math.ceil(rest().length / REST) }, (_, i) => rest().slice(i * REST, (i + 1) * REST))
  const first = () => (
    <Show when={needs()[0]} keyed>
      {(n: Need) => <NeedCard need={n} />}
    </Show>
  )
  return (
    <Show
      when={isWide()}
      fallback={
        <Column testTag="you" gap={8}>
          <Title note={count() || undefined}>For you</Title>
          <Show when={count()} fallback={<Nothing />}>
            {first()}
            <Show when={needs().length > 1}>
              <Row gap={8} padding={[6, 2]}>
                <Row gap={4}>
                  <For
                    each={[
                      ...new Set(
                        needs()
                          .slice(1)
                          .map((n) => hueIn(n.project_id)),
                      ),
                    ].slice(0, 4)}
                  >
                    {(hue) => <Square hue={hue} />}
                  </For>
                </Row>
                <Text
                  testTag="you-more"
                  role="small"
                  tone="secondary"
                  weight={1}
                  maxLines={1}
                  onPress={() => setAll(!all())}
                >
                  {`${needs().length - 1} more: ${needWords(needs().slice(1))}`}
                </Text>
                <Icon name={all() ? 'chevron-down' : 'chevron-right'} size={16} tone="muted" />
              </Row>
              <Show when={all()}>
                <For each={needs().slice(1)}>{(n) => <NeedCard need={n} />}</For>
              </Show>
            </Show>
          </Show>
        </Column>
      }
    >
      <Card testTag="you">
        <Row gap={16} align="stretch" weight={1}>
          <Column gap={0} width={128}>
            <Text role="smallStrong">For you</Text>
            <Text testTag="you-count" role="display" size={52}>
              {String(count())}
            </Text>
            <Text role="small" tone="muted">
              {needWords(needs())}
            </Text>
            <Show when={hidden() > 0 || all()}>
              <Row padding={[8, 0, 0, 0]}>
                <Button testTag="you-all" small kind="soft" onPress={() => setAll(!all())}>
                  {all() ? 'Show less' : 'Show all'}
                </Button>
              </Row>
            </Show>
          </Column>
          <Column weight={1} gap={8} justify={count() ? undefined : 'center'}>
            <Show when={count()} fallback={<Nothing />}>
              {first()}
              <For each={rows()}>
                {(row) => (
                  <Row gap={8} align="stretch" weight={all() ? undefined : 1}>
                    <For each={row}>{(n) => <WaitCard need={n} hue={hueIn(n.project_id)} weight={1} />}</For>
                    <Show when={all() || rows().length > 1}>
                      <For each={Array.from({ length: REST - row.length }, (_, i) => i)}>
                        {() => <Column weight={1} />}
                      </For>
                    </Show>
                  </Row>
                )}
              </For>
            </Show>
          </Column>
        </Row>
      </Card>
    </Show>
  )
}

/** A question with its answers, or a small card. */
export const NeedCard = (props: { need: Need; plain?: boolean; act?: boolean }) => {
  const hue = () => (props.plain ? undefined : hueIn(props.need.project_id))
  return (
    <Show when={props.need.kind === 'ask'} fallback={<WaitCard {...props} hue={hue()} />}>
      <AskCard need={props.need} hue={hue()} />
    </Show>
  )
}

const Nothing = () => (
  <Row testTag="nothing-waits" gap={8} padding={[6, 0]}>
    <Icon name="circle-check" size={16} tone="success" />
    <Text role="small" tone="secondary" weight={1}>
      Nothing waits for you.
    </Text>
  </Row>
)

// ── Who works ───────────────────────────────────────────────────────────────

const WORKERS = 5

export function WorkingNow(props: { project?: boolean }) {
  const o = () => overview() as Overview
  const [all, setAll] = createSignal(false)
  const count = () => o().working.length + o().left_out.working
  const shown = () => o().working.slice(0, all() ? undefined : WORKERS)
  return (
    <Card testTag="work" gap={8}>
      <Title
        note={count() || undefined}
        end={
          <Show when={o().working.length > WORKERS}>
            <Text
              testTag="work-all"
              role="small"
              tone="secondary"
              onPress={() => setAll(!all())}
              a11yLabel={all() ? 'Show less' : `Show all ${count()}`}
            >
              {all() ? 'Less' : `${o().working.length - WORKERS} more`}
            </Text>
          </Show>
        }
      >
        Working now
      </Title>
      <For
        each={shown()}
        fallback={
          <Text testTag="nobody-works" role="small" tone="muted">
            Nobody is at work now.
          </Text>
        }
      >
        {(w) => <WorkRow work={w} project={props.project} />}
      </For>
    </Card>
  )
}

// ── A project ───────────────────────────────────────────────────────────────

function ProjectTile(props: { id: string }) {
  const p = createMemo(() => projectRow(props.id) as ProjectRow)
  const hue = () => hueOfProject(p())
  const current = createMemo(() => currentOf(p()))
  const week = () =>
    p()
      .days.slice(-7)
      .reduce((sum, n) => sum + n, 0)
  const health = () => projectHealth(p())
  return (
    <Show when={p()}>
      <Card
        testTag={`project-${props.id}`}
        gap={4}
        a11yLabel={`${p().name}, ${p().counts.done} of ${p().counts.total} done, ${health().text}${p().for_you ? `, ${p().for_you} for you` : ''}`}
        onPress={() => showProject(props.id)}
      >
        <Row gap={8}>
          <Square hue={hue()} />
          <Text role="strong" weight={1} maxLines={1}>
            {p().name}
          </Text>
          <Show when={p().for_you}>
            <Icon name="hand" size={15} tone="attention" />
            <Text role="smallStrong" tone="attention">
              {String(p().for_you)}
            </Text>
          </Show>
        </Row>
        <Show when={isWide()}>
          <How health={health()} />
        </Show>
        <Column weight={1} align="center" justify="center" padding={[8, 0]}>
          <ProjectRing project={p()} size={isWide() ? 148 : 120} detail={isWide()} />
        </Column>
        <Show when={isWide()} fallback={<How health={health()} />}>
          <Show
            when={current()}
            fallback={
              <>
                <Text role="smallStrong" maxLines={1}>
                  {p().milestones.length ? 'No open milestone' : 'Give it a first milestone'}
                </Text>
                <Text role="small" tone="muted" maxLines={1}>
                  {p().milestones.length ? `${p().milestones.length} completed` : 'and it gets a date'}
                </Text>
              </>
            }
          >
            <Row gap={7}>
              <Text role="smallStrong" maxLines={1}>
                {current()?.name}
              </Text>
              <Text role="small" tone="muted" maxLines={1}>
                {`${current()?.counts.done}/${current()?.counts.total}`}
              </Text>
            </Row>
            <Dates project={p()} />
          </Show>
          <Row gap={8} align="end" padding={[10, 0, 0, 0]}>
            <Chart
              kind="bar"
              weight={1}
              height={24}
              a11yLabel={`Done each day, two weeks; ${week()} this week`}
              series={p().days}
              hues={[hue()]}
              tones={hue() === 'none' ? p().days.map(() => 'muted' as const) : undefined}
              highlight={Math.max(0, p().days.length - 7)}
              zeros
            />
            <Text role="smallStrong">{String(week())}</Text>
            <Text role="small" tone="muted">
              this week
            </Text>
          </Row>
        </Show>
      </Card>
    </Show>
  )
}

/** `Due Dec 20, lands Dec 22`: of the milestone it is at. */
function Dates(props: { project: ProjectRow }) {
  const m = () => currentOf(props.project)
  const due = () => m()?.due ?? null
  const lands = () => m()?.lands ?? null
  const both = () => lands() !== null && lands() !== due()
  return (
    <Row gap={4} wrap>
      <Text role="small" tone="muted" maxLines={1}>
        {`${due() === null ? 'No due date' : `Due ${endWords(when(), due() as number)}`}${both() ? ',' : ''}`}
      </Text>
      <Show when={both()}>
        <Text
          role="small"
          tone={due() === null ? 'muted' : (milestoneHealth(m() as never, when()).tone ?? 'muted')}
          maxLines={1}
        >
          {`lands ${endWords(when(), lands() as number)}`}
        </Text>
      </Show>
    </Row>
  )
}

// ── What happened ───────────────────────────────────────────────────────────

const NEWS = 4

function JustNow() {
  const [all, setAll] = createSignal(false)
  const o = () => overview() as Overview
  const news = () => o().recent.slice(0, all() ? undefined : NEWS)
  return (
    <Card testTag="news" gap={12}>
      <Title
        end={
          <Show when={o().recent.length > NEWS}>
            <IconButton
              testTag="news-all"
              icon={all() ? 'chevrons-down-up' : 'chevrons-up-down'}
              label={all() ? 'Show less' : 'Show more of what happened'}
              size={24}
              tone="muted"
              onPress={() => setAll(!all())}
            />
          </Show>
        }
      >
        Just now
      </Title>
      <For
        each={news()}
        fallback={
          <Text role="small" tone="muted">
            Nothing happened yet.
          </Text>
        }
      >
        {(n) => <NewsRow news={n} />}
      </For>
    </Card>
  )
}

const titleOf = (n: Recent) => n.ticket?.title ?? n.milestone?.name ?? ''
/** What a touch on a piece of news opens. */
export const openNews = (n: Recent) => {
  if (n.ticket) void openTicket(n.ticket.key)
  else if (n.project_id) showProject(n.project_id)
}

function NewsRow(props: { news: Recent }) {
  const n = () => props.news
  const who = () => nameOfPerson(n().who)
  const project = () => projectRow(n().project_id)
  return (
    <Row gap={11}>
      <Person id={n().who} size={22} />
      <Show
        when={isWide()}
        fallback={
          <Column gap={0} weight={1}>
            <Text role="small" tone="default" maxLines={1} onPress={() => openNews(n())}>
              {titleOf(n())}
            </Text>
            <Text role="small" tone="muted" maxLines={1}>
              {didWords(n(), who(), true)}
            </Text>
          </Column>
        }
      >
        <Text role="small" tone="muted" maxLines={1}>
          {didWords(n(), who())}
        </Text>
        <Text role="small" tone="default" weight={1} maxLines={1} onPress={() => openNews(n())}>
          {titleOf(n())}
        </Text>
      </Show>
      <Show when={project()}>{(p: () => ProjectRow) => <Square hue={hueOfProject(p())} size={8} />}</Show>
      <Since at={n().at} />
    </Row>
  )
}

// ── Tickets done ────────────────────────────────────────────────────────────

const WEEKS = 16

/** The days of the last 16 weeks, a column each from Monday on, and the ones of this week to come. */
export function heatOf(byDay: readonly number[], today: number) {
  const level = levels(byDay)
  const monday = today - weekdayOf(today)
  const start = monday - (WEEKS - 1) * 7
  return Array.from({ length: WEEKS * 7 }, (_, i) => {
    const day = start + i
    const n = byDay[byDay.length - 1 - (today - day)]
    const date = dateOf(day, today)
    return {
      r: i % 7,
      c: Math.floor(i / 7),
      ...(day > today ? { ahead: true } : { level: level(n ?? 0) }),
      label: `${date}, ${day > today ? 'to come' : n ? `${n} done` : 'none done'}`,
    }
  })
}

export function Heat(props: { selected?: [number, number]; onSelect?: (r: number, c: number) => void }) {
  const cells = createMemo(() => heatOf((overview() as Overview).by_day, when().today))
  return (
    <HeatGrid
      testTag="heat"
      a11yLabel={`Tickets done, ${WEEKS} weeks`}
      weight={1}
      rows={WEEKDAYS}
      columns={Array.from({ length: WEEKS }, (_, i) => `week ${i + 1} of ${WEEKS}`)}
      cells={cells()}
      cell={14}
      ink
      selected={props.selected}
      onSelect={props.onSelect}
    />
  )
}

function Week() {
  const o = () => overview() as Overview
  const [cell, setCell] = createSignal<[number, number] | undefined>()
  const picked = () => {
    const at = cell()
    return at && heatOf(o().by_day, when().today)[at[1] * 7 + at[0]]?.label
  }
  const numbers = () => (
    <Column gap={0} width={isWide() ? 114 : undefined}>
      <Text role="smallStrong">This week</Text>
      <Text testTag="this-week" role="display" size={isWide() ? 52 : 32}>
        {String(o().this_week)}
      </Text>
      <Text role="small" tone="muted">
        {weekWords(o().this_week, o().last_week)}
      </Text>
    </Column>
  )
  const grid = () => (
    <Column gap={10} weight={isWide() ? 1 : undefined}>
      <Title note={picked() ?? `${WEEKS} weeks`}>Tickets done</Title>
      <Heat
        selected={cell()}
        onSelect={(r, c) => {
          const at = cell()
          setCell(at && at[0] === r && at[1] === c ? undefined : [r, c])
        }}
      />
    </Column>
  )
  return (
    <Card testTag="week" gap={14}>
      <Show
        when={isWide()}
        fallback={
          <>
            {numbers()}
            {grid()}
          </>
        }
      >
        <Row gap={24} align="stretch" weight={1}>
          {numbers()}
          {grid()}
        </Row>
      </Show>
    </Card>
  )
}
