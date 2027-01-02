/** The pages a kanban of projects has: the pulse of all of them, one project, when they land, a ticket's side, a board. */
import {
  type BlockState,
  Blocks,
  Button,
  Card,
  Chart,
  Column,
  createSignal,
  For,
  HeatGrid,
  Icon,
  type JSX,
  Lanes,
  Meter,
  Page,
  Ring,
  type RingArc,
  Row,
  Scroll,
  Show,
  Spine,
  type SpineItem,
  Steps,
  Text,
  Tiles,
  type TilesLayout,
  Timeline,
  useEnv,
} from '@iii-dev/native-ui'
import {
  arcsOf,
  blockOf,
  currentOf,
  dateOf,
  dayOf,
  daysOf,
  healthOf,
  isDone,
  lateOf,
  milestoneTracks,
  NEWS,
  PROJECTS,
  type Project,
  PULSE,
  partsOf,
  percentOf,
  projectTracks,
  TICKETS,
  type Ticket,
  TODAY,
  ticketsOf,
  WAITING,
  WEBHOOKS,
  WORKING,
  type Work,
  wordsOf,
} from './acme'
import {
  Ago,
  FIRST,
  How,
  Landing,
  MilestoneCard,
  Person,
  Question,
  REST,
  Say,
  Square,
  Title,
  useNow,
  usePace,
  Wait,
} from './shared'

const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']

/** A page whose tiles take all of it, and scroll when they are taller. */
function Mosaic(props: { title: string; subtitle?: string; children: JSX.Element }) {
  return (
    <Page title={props.title} subtitle={props.subtitle}>
      <Column weight={1} padding={[4, 16, 16, 16]}>
        {props.children}
      </Column>
    </Page>
  )
}

// ── The pulse of every project ──────────────────────────────────────────────

const IDS = PROJECTS.map((p) => p.id)
const PULSE_LAYOUTS: TilesLayout[] = [
  {
    rows: [
      { each: ['you'], min: 280 },
      { each: IDS, min: 150 },
      { each: ['work', 'news', 'week'], min: 280 },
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
      { each: IDS, min: 190, grow: true },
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

function ForYou() {
  const env = useEnv()
  const wide = () => env.windowClass === 'wide'
  const count = (
    <Column gap={0} width={wide() ? 128 : undefined}>
      <Title>For you</Title>
      <Text role="display" size={wide() ? 52 : 32}>
        {String(WAITING.length)}
      </Text>
      <Text role="small" tone="muted">
        2 ask, 1 is ready
      </Text>
    </Column>
  )
  return (
    <Card testTag="you">
      <Show
        when={wide()}
        fallback={
          <Column gap={10}>
            {count}
            <Question waiting={FIRST} />
          </Column>
        }
      >
        <Row gap={16} align="stretch" weight={1}>
          {count}
          <Column weight={1} gap={8}>
            <Question waiting={FIRST} />
            <Row gap={8} align="stretch" weight={1}>
              <For each={REST}>{(w) => <Wait waiting={w} />}</For>
            </Row>
          </Column>
        </Row>
      </Show>
    </Card>
  )
}

function ProjectTile(props: { project: Project }) {
  const now = useNow()
  const p = () => props.project
  const current = () => currentOf(p())
  const late = () => (current()?.lands ?? 0) > (current()?.due ?? 0)
  return (
    <Card testTag={`project-${p().id}`} gap={4}>
      <Row gap={8}>
        <Square hue={p().hue} label={p().name} />
        <Text role="strong" weight={1} maxLines={1}>
          {p().name}
        </Text>
        <Show when={p().asks}>
          <Icon name="hand" size={15} tone="attention" />
          <Text role="smallStrong" tone="attention">
            {String(p().asks)}
          </Text>
        </Show>
      </Row>
      <How health={p().health} />
      <Column weight={1} align="center" justify="center" padding={[8, 0]}>
        <Ring
          testTag={`ring-${p().id}`}
          label={`${p().name}, ${p().done} of ${p().all} done, ${p().health.text}`}
          parts={partsOf(p())}
          arcs={arcsOf(p())}
          hue={p().hue}
          text={String(percentOf(p()))}
          unit="%"
          detail={`${p().done} of ${p().all}`}
          size={148}
        />
      </Column>
      <Row gap={7}>
        <Text role="smallStrong" maxLines={1}>
          {current()?.name ?? 'Give it a first milestone'}
        </Text>
        <Show when={current()}>
          {(m) => <Text role="small" tone="muted" maxLines={1}>{`${m().done}/${m().all}`}</Text>}
        </Show>
      </Row>
      <Row gap={4} wrap>
        <Text role="small" tone="muted" maxLines={1}>
          {current() ? `Due ${dateOf(dayOf(now, current()?.due ?? 0))}` : 'and it gets a date'}
        </Text>
        <Show when={current() && current()?.lands !== current()?.due}>
          <Text role="small" tone={late() ? 'attention' : 'success'} maxLines={1}>
            {`lands ${dateOf(dayOf(now, current()?.lands ?? 0))}`}
          </Text>
        </Show>
      </Row>
      <Row gap={8} align="end" padding={[10, 0, 0, 0]}>
        <Chart
          kind="bar"
          weight={1}
          height={24}
          a11yLabel="Done each day, two weeks"
          series={p().days}
          hues={[p().hue]}
          tones={p().hue === 'none' ? p().days.map(() => 'muted') : null}
          highlight={7}
          zeros
        />
        <Text role="smallStrong">
          {String(
            p()
              .days.slice(7)
              .reduce((sum, n) => sum + n, 0),
          )}
        </Text>
        <Text role="small" tone="muted">
          a week
        </Text>
      </Row>
    </Card>
  )
}

/** Who works now, on what, and how much was done in each of the last minutes. */
function WorkRow(props: { work: Work; trace?: boolean }) {
  const w = () => props.work
  const trace = () => Array.from({ length: 24 }, (_, i) => ((i * 5 + w().since) % 7) + (i % 6 === 2 ? 5 : 1))
  return (
    <Row gap={10}>
      <Person who={w().who} size={28} />
      <Column weight={1} gap={0}>
        <Text role="small" tone="default" maxLines={1}>
          {w().title}
        </Text>
        <Row gap={6}>
          <Show when={props.trace}>
            <Square hue={w().project.hue} label={w().project.name} size={8} />
          </Show>
          <Text role="small" tone="muted" maxLines={1}>
            {props.trace ? w().project.name : w().detail}
          </Text>
        </Row>
      </Column>
      <Show when={props.trace}>
        <Chart
          kind="bar"
          width={108}
          height={18}
          series={trace()}
          tones={trace().map((_, i) => (i === 23 ? 'secondary' : 'faint'))}
          hues={['none']}
        />
      </Show>
      <Ago minutes={w().since} />
    </Row>
  )
}

function Working(props: { children?: JSX.Element }) {
  return (
    <Card testTag="work" gap={8}>
      <Title note="7">Working now</Title>
      <Column gap={8}>
        <For each={WORKING}>{(w) => <WorkRow work={w} trace />}</For>
      </Column>
      {props.children}
    </Card>
  )
}

function News() {
  return (
    <Card testTag="news" gap={12}>
      <Title>Just now</Title>
      <For each={NEWS}>
        {(n) => (
          <Row gap={11}>
            <Person who={n.who} size={22} />
            <Text role="small" tone="muted">
              {n.what}
            </Text>
            <Text role="small" tone="default" weight={1} maxLines={1}>
              {n.title}
            </Text>
            <Square hue={n.project.hue} label={n.project.name} size={8} />
            <Ago minutes={n.since} />
          </Row>
        )}
      </For>
    </Card>
  )
}

/** The cells of 16 weeks, a column each: how full, and the days to come. */
export const pulseCells = (now: number) =>
  PULSE.map((n, i) => ({
    r: i % 7,
    c: Math.floor(i / 7),
    ...(i > TODAY ? { ahead: true } : { level: Math.min(1, n / 8) }),
    label: `${dateOf(dayOf(now, i - TODAY))}, ${i > TODAY ? 'to come' : `${n} done`}`,
  }))

export function Pulse(props: {
  tag: string
  now: number
  onSelect?: (r: number, c: number) => void
  selected?: [number, number]
}) {
  const now = props.now
  return (
    <HeatGrid
      testTag={props.tag}
      a11yLabel="Tickets done, 16 weeks"
      weight={1}
      rows={WEEKDAYS}
      columns={Array.from({ length: 16 }, (_, i) => `week of ${dateOf(dayOf(now, i * 7 - TODAY))}`)}
      cells={pulseCells(now)}
      cell={14}
      ink
      selected={props.selected}
      onSelect={props.onSelect}
    />
  )
}

function Week() {
  const [cell, setCell] = createSignal<[number, number] | undefined>()
  const now = useNow()
  const said = () => {
    const [r, c] = cell() ?? [0, 0]
    return cell() ? (pulseCells(now)[c * 7 + r]?.label ?? '') : '16 weeks'
  }
  return (
    <Card testTag="week">
      <Row gap={24} align="stretch" weight={1}>
        <Column gap={0} width={114}>
          <Title>This week</Title>
          <Text role="display" size={52}>
            23
          </Text>
          <Text role="small" tone="muted">
            2 less than last
          </Text>
        </Column>
        <Column gap={10} weight={1}>
          <Title note={said()}>Tickets done</Title>
          <Pulse tag="heat" now={now} selected={cell()} onSelect={(r, c) => setCell([r, c])} />
        </Column>
      </Row>
    </Card>
  )
}

export function PulsePage() {
  return (
    <Mosaic title="All projects" subtitle="Tue Dec 15">
      <Tiles testTag="pulse" weight={1} ids={['you', 'work', ...IDS, 'news', 'week']} layouts={PULSE_LAYOUTS}>
        <ForYou />
        <Working />
        <For each={PROJECTS}>{(p) => <ProjectTile project={p} />}</For>
        <News />
        <Week />
      </Tiles>
    </Mosaic>
  )
}

// ── One project ─────────────────────────────────────────────────────────────

const LEGEND: [state: BlockState, name: string, count: (p: Project) => number][] = [
  ['done', 'Done', (p) => p.done],
  ['review', 'In review', (p) => p.review],
  ['doing', 'In progress', (p) => p.doing],
  ['todo', 'To do', (p) => p.all - p.done - p.review - p.doing],
]

function Legend(props: { project: Project; two?: boolean }) {
  const entry = ([state, name, count]: (typeof LEGEND)[number]) => (
    <Row gap={9} weight={props.two ? 1 : undefined}>
      <Blocks label={name} size="square" side={12} hue={props.project.hue} items={[{ state }]} />
      <Text role="small" tone="secondary" weight={1}>
        {name}
      </Text>
      <Text role="smallStrong">{String(count(props.project))}</Text>
    </Row>
  )
  return (
    <Show when={props.two} fallback={<Column gap={10}>{LEGEND.map(entry)}</Column>}>
      <Column gap={12}>
        <Row gap={24}>{LEGEND.slice(0, 2).map(entry)}</Row>
        <Row gap={24}>{LEGEND.slice(2).map(entry)}</Row>
      </Column>
    </Show>
  )
}

/** The ring of a project whose arcs can be picked: the middle then says that milestone's count. */
function ProjectRing(props: { size: number; picked: string | null; onPick: (id: string | null) => void }) {
  const p = WEBHOOKS
  const m = () => p.milestones.find((x) => x.id === props.picked)
  return (
    <Ring
      testTag="project-ring"
      label={`${p.name}, ${p.done} of ${p.all} done, ${p.health.text}`}
      parts={partsOf(m() ?? p)}
      arcs={arcsOf(p)}
      hue={p.hue}
      text={String(m()?.done ?? percentOf(p))}
      unit={m() ? `/${m()?.all}` : '%'}
      detail={m() ? m()?.name : `${p.done} of ${p.all} done`}
      size={props.size}
      numbers
      selected={props.picked}
      onSelect={props.onPick}
    />
  )
}

const MILESTONES = WEBHOOKS.milestones.map((m) => m.id)
const PROJECT_LAYOUTS: TilesLayout[] = [
  { rows: [{ each: ['progress', 'you', ...MILESTONES, 'land', 'work', 'news'], min: 4000 }] },
  {
    from: 720,
    rows: [{ cells: [{ tiles: ['progress', 'you', 'work'] }, { tiles: [...MILESTONES, 'land', 'news'] }] }],
  },
  {
    from: 1100,
    rows: [
      {
        grow: true,
        cells: [
          { width: 392, tiles: ['progress'] },
          { tiles: [...MILESTONES, 'land'] },
          { width: 352, tiles: ['you', 'work', 'news'] },
        ],
      },
    ],
  },
]

export function ProjectPage() {
  const p = WEBHOOKS
  const pacing = usePace()
  const [arc, setArc] = createSignal<string | null>(null)
  const [ticket, setTicket] = createSignal<string | null>(null)
  return (
    <Mosaic title={p.name} subtitle={`${p.done} of ${p.all} done, ${p.health.text}`}>
      <Tiles
        testTag="project"
        weight={1}
        ids={['progress', ...MILESTONES, 'land', 'you', 'work', 'news']}
        layouts={PROJECT_LAYOUTS}
      >
        <Card testTag="progress" gap={16}>
          <Title>Progress</Title>
          <Column align="center">
            <ProjectRing size={285} picked={arc()} onPick={setArc} />
          </Column>
          <Legend project={p} two />
          <Row>
            <Text role="smallStrong" weight={1}>
              Done each week
            </Text>
            <Text role="small" tone="muted">
              5 a week
            </Text>
          </Row>
          <Chart
            testTag="weeks"
            kind="bar"
            weight={1}
            height={150}
            series={[3, 4, 4, 5, 5, 5, 5, 5]}
            hues={[p.hue]}
            highlight={7}
            values
          />
          <Say pacing={pacing} project={p} />
        </Card>
        <For each={p.milestones}>
          {(m) => <MilestoneCard milestone={m} hue={p.hue} side={22} words picked={ticket()} onPick={setTicket} />}
        </For>
        <Card testTag="land" gap={8}>
          <Title>Will it land?</Title>
          <Landing pacing={pacing} height={200} />
        </Card>
        <Card testTag="project-you" gap={8}>
          <Title note="3">For you</Title>
          <Question waiting={FIRST} />
          <For each={REST.filter((w) => w.project === p)}>{(w) => <Wait waiting={w} />}</For>
        </Card>
        <Card testTag="project-work" gap={12}>
          <Title note="5">Working now</Title>
          <For each={WORKING}>{(w) => <WorkRow work={w} />}</For>
        </Card>
        <Card testTag="project-news" gap={12}>
          <Title>Just now</Title>
          <For each={NEWS}>
            {(n) => (
              <Row gap={8}>
                <Column gap={0} weight={1}>
                  <Text role="small" tone="default" maxLines={1}>
                    {n.title}
                  </Text>
                  <Text role="small" tone="muted" maxLines={1}>
                    {n.what}
                  </Text>
                </Column>
                <Ago minutes={n.since} />
              </Row>
            )}
          </For>
        </Card>
      </Tiles>
    </Mosaic>
  )
}

// ── When they land ──────────────────────────────────────────────────────────

/** Every project on one axis: capsules on as many lines as they need. */
export function TimelinePage() {
  const now = useNow()
  const [picked, setPicked] = createSignal<(string | null)[]>([])
  return (
    <Page title="All projects" subtitle="2 milestones are due in the next 7 days">
      <Scroll weight={1}>
        <Column gap={14} padding={16}>
          <Text testTag="tl-last" role="code" tone="secondary">
            {picked().join(' ') || 'none'}
          </Text>
          <Timeline
            testTag="timeline"
            from={dayOf(now, -37)}
            to={dayOf(now, 54)}
            zone="Etc/UTC"
            now
            nowLabel="Today"
            months
            tracks={projectTracks(now)}
            selected={picked()[0]}
            onSelect={(...args) => setPicked(args.map((a) => a ?? null))}
          />
          <Row gap={12} align="stretch" wrap>
            <For each={PROJECTS.slice(0, 3)}>
              {(p) => {
                const m = currentOf(p) ?? p.milestones[0]
                return (
                  <Card gap={6} width={220}>
                    <Row gap={5} align="end">
                      <Text role="title">{String(m.due)}</Text>
                      <Text role="small" tone="muted">
                        days left
                      </Text>
                    </Row>
                    <Text role="smallStrong">{m.name}</Text>
                    <Bar project={p} counted={m} />
                    <Text role="small" tone={m.lands > m.due ? 'attention' : 'success'}>
                      {lateOf(m.lands - m.due)}
                    </Text>
                  </Card>
                )
              }}
            </For>
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

/** How far something is, as a bar in the language of the parts. */
export function Bar(props: { project: Project; counted: Parameters<typeof partsOf>[0] }) {
  const all = () => partsOf(props.counted)
  return (
    <Meter
      thickness={6}
      values={all().map((q) => q.value)}
      states={all().map((q) => q.state)}
      hues={all().map(() => props.project.hue)}
      labels={all().map((q) => LEGEND.find(([state]) => state === q.state)?.[1] ?? '')}
      max={props.counted.all}
    />
  )
}

/** One project: a lane for each milestone, a block for each ticket, and what is in the one that is picked. */
export function ProjectTimePage() {
  const now = useNow()
  const env = useEnv()
  const p = WEBHOOKS
  const pacing = usePace()
  const [picked, setPicked] = createSignal<string | null>('sp')
  const [ticket, setTicket] = createSignal<string | null>(null)
  const m = () => p.milestones.find((x) => x.id === picked()) ?? p.milestones[1]
  const tickets = (state: BlockState) => ticketsOf(m().id).filter((t) => t.state === state)
  return (
    <Page title={p.name} subtitle={`${p.done} of ${p.all} done, ${p.health.text}`}>
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Tiles
            testTag="project-time"
            ids={['ring', 'land', 'you']}
            layouts={[
              { rows: [{ each: ['ring', 'land', 'you'], min: 320 }] },
              {
                from: 1100,
                rows: [
                  { cells: [{ width: 392, tiles: ['ring'] }, { tiles: ['land'] }, { width: 352, tiles: ['you'] }] },
                ],
              },
            ]}
          >
            <Card>
              <Row gap={24}>
                <ProjectRing size={168} picked={picked()} onPick={setPicked} />
                <Column weight={1}>
                  <Legend project={p} />
                </Column>
              </Row>
            </Card>
            <Card gap={8}>
              <Say pacing={pacing} project={p} />
              <Landing pacing={pacing} height={136} />
            </Card>
            <Card gap={8}>
              <Title note="3">For you</Title>
              <Question waiting={FIRST} />
            </Card>
          </Tiles>
          <Timeline
            testTag="milestones"
            from={dayOf(now, -37)}
            to={dayOf(now, 32)}
            zone="Etc/UTC"
            now
            nowLabel="Today"
            months
            tracks={milestoneTracks(now, p)}
            selected={picked()}
            onSelect={(track, _, item) => {
              setPicked(track)
              setTicket(item ?? null)
            }}
          />
          <Row gap={12}>
            <Text role="strong">{m().name}</Text>
            <Text testTag="picked-ticket" role="small" tone="muted" weight={1}>
              {ticket() ?? `${m().all - m().done} left, due ${dateOf(dayOf(now, m().due))}, ${wordsOf(now, m())}`}
            </Text>
          </Row>
          <Show when={env.windowClass === 'wide'}>
            <Row gap={16} align="start">
              <For each={['todo', 'doing', 'review'] as BlockState[]}>
                {(state) => (
                  <Column gap={9} weight={1}>
                    <Row gap={7}>
                      <Blocks label={state} size="square" side={11} hue={p.hue} items={[{ state }]} />
                      <Title note={String(tickets(state).length)}>{LEGEND.find(([s]) => s === state)?.[1] ?? ''}</Title>
                    </Row>
                    <For each={tickets(state).slice(0, 4)}>{(t) => <TicketCard ticket={t} />}</For>
                  </Column>
                )}
              </For>
            </Row>
          </Show>
        </Column>
      </Scroll>
    </Page>
  )
}

/** What lands next, on a phone: the present, what waits for the person, then a date at a time. */
export function NextPage() {
  const now = useNow()
  const next = PROJECTS.flatMap((p) =>
    p.milestones.filter((m) => !isDone(m) && m.from < 20).map((m) => ({ p, m })),
  ).sort((a, b) => a.m.due - b.m.due)
  const [open, setOpen] = createSignal(false)
  const items = (): SpineItem[] => [
    { mark: 'done' },
    { mark: 'now', label: 'Today' },
    { mark: 'ask', label: 'For you', detail: '1 of 4', tone: 'attention' },
    ...next.map(({ m }) => ({ label: dateOf(dayOf(now, m.due)), detail: daysOf(m.due), mark: 'due' as const })),
  ]
  return (
    <Page title="All projects" subtitle="2 milestones are due in the next 7 days">
      <Scroll weight={1}>
        <Column padding={16}>
          <Spine testTag="spine" items={items()}>
            <Card testTag="spine-done" onPress={() => setOpen((v) => !v)}>
              <Row>
                <Text role="small" tone="secondary" weight={1}>
                  4 done
                </Text>
                <Icon name="chevrons-up-down" size={14} tone="muted" />
              </Row>
              <Show when={open()}>
                <For each={PROJECTS.flatMap((p) => p.milestones.filter(isDone))}>
                  {(m) => <Text role="small">{`${m.name}, ${wordsOf(now, m)}`}</Text>}
                </For>
              </Show>
            </Card>
            <Button testTag="spine-working" small>
              7 working
            </Button>
            <Question waiting={FIRST} />
            <For each={next}>
              {({ p, m }) => (
                <Card testTag={`next-${m.id}`} gap={10}>
                  <Row gap={8}>
                    <Square hue={p.hue} label={p.name} />
                    <Text role="strong" weight={1} maxLines={1}>
                      {m.name}
                    </Text>
                    <Text role="small" tone="muted">{`${m.done}/${m.all}`}</Text>
                  </Row>
                  <Bar project={p} counted={m} />
                  <Row>
                    <Text role="small" tone="muted" weight={1}>
                      {p.name}
                    </Text>
                    <How
                      health={
                        m.lands === m.due
                          ? { text: 'On the day', tone: 'muted', icon: 'clock' }
                          : healthOf(m.lands - m.due)
                      }
                    />
                  </Row>
                </Card>
              )}
            </For>
          </Spine>
        </Column>
      </Scroll>
    </Page>
  )
}

// ── A ticket ────────────────────────────────────────────────────────────────

function TicketCard(props: { ticket: Ticket }) {
  const t = () => props.ticket
  return (
    <Card gap={6} tone={t().ask ? 'attention' : 'default'}>
      <Text maxLines={2}>{t().title}</Text>
      <Row gap={8}>
        <Text role="idSmall" tone="muted">
          {t().key}
        </Text>
        <Text role="small" tone={t().ask ? 'attention' : 'muted'} weight={1} maxLines={1}>
          {t().now}
        </Text>
        <Show when={t().who}>{(who) => <Person who={who()} size={22} />}</Show>
      </Row>
    </Card>
  )
}

const PLAN: [title: string, end: string][] = [
  ['Read how others sign', '09:12'],
  ['Sign the raw body', '10:40'],
  ['Verify in constant time', '11:55'],
  ['Measure the cost', '13:31'],
  ['Overlap of two keys', 'you'],
  ['QA Engineer checks it', ''],
]

/** The side of a ticket: what done means inside the ring and the plan outside, the steps, and its milestones. */
export function TicketPage() {
  const at = 4
  const arcs: RingArc[] = PLAN.map(([title], i) => ({
    id: `step-${i}`,
    label: `${title}, ${i < at ? 'done' : i === at ? 'waits for you' : 'to do'}`,
    value: 1,
    ...(i < at && { parts: [{ state: 'done', value: 1 }] }),
    ...(i === at && { tone: 'attention' }),
  }))
  const mine = 'KAN-58'
  return (
    <Page title={mine} subtitle="Sign webhook payloads with HMAC-SHA256">
      <Scroll weight={1}>
        <Column gap={20} padding={16} width={320}>
          <Row gap={18}>
            <Ring
              testTag="ticket-ring"
              label="4 of 5 met, step 5 of 6"
              hue="blue"
              size={112}
              parts={[{ state: 'done', value: 4 }]}
              total={5}
              arcs={arcs}
              text="4"
              unit="/5"
            />
            <Column gap={0} weight={1}>
              <Text role="smallStrong">4 of 5 met</Text>
              <Text role="small" tone="muted">
                Inside: what done means
              </Text>
              <Text role="smallStrong">Step 5 of 6</Text>
              <Text role="small" tone="muted">
                Outside: the plan
              </Text>
            </Column>
          </Row>
          <Steps
            testTag="plan"
            items={PLAN.map(([title, end], i) => ({
              title,
              end,
              state: i < at ? 'done' : i === at ? 'active' : 'pending',
            }))}
          />
          <For each={WEBHOOKS.milestones.slice(1, 3)}>
            {(m) => <MilestoneCard milestone={m} hue={WEBHOOKS.hue} picked={mine} />}
          </For>
        </Column>
      </Scroll>
    </Page>
  )
}

// ── A board ─────────────────────────────────────────────────────────────────

const LANES: [state: BlockState, title: string][] = [
  ['todo', 'To do'],
  ['doing', 'In progress'],
  ['review', 'In review'],
  ['done', 'Done'],
]

/** Four lanes with their state before the title; the last one is folded until it is asked for. */
export function BoardPage() {
  const [folded, setFolded] = createSignal(LANES.map(([state]) => state === 'done'))
  const [lane, setLane] = createSignal(1)
  const inLane = (state: BlockState) => TICKETS.filter((t) => t.state === state)
  const fold = (i: number, value: boolean) => setFolded((all) => all.map((v, at) => (at === i ? value : v)))
  return (
    <Page
      title={WEBHOOKS.name}
      top={
        <Row gap={8} padding={[8, 16]}>
          <Button testTag="bd-fold" small kind="soft" onPress={() => setFolded((all) => all.map((_, i) => i === 3))}>
            Fold Done
          </Button>
          <Button testTag="bd-fold-all" small kind="soft" onPress={() => setFolded(LANES.map(() => true))}>
            Fold them all
          </Button>
        </Row>
      }
    >
      <Column weight={1} padding={[0, 16]}>
        <Lanes
          testTag="board"
          weight={1}
          titles={LANES.map(([, title]) => title)}
          counts={LANES.map(([state]) => String(inLane(state).length))}
          marks={LANES.map(([state]) =>
            state === 'done' ? { icon: 'circle-check', tone: 'success' } : { state, hue: WEBHOOKS.hue },
          )}
          folded={folded()}
          laneWidth={280}
          selected={lane()}
          onSelect={(i) => {
            setLane(i)
            fold(i, false)
          }}
        >
          <For each={LANES}>
            {([state]) => (
              <Scroll weight={1}>
                <Column gap={9} padding={[0, 0, 16, 0]}>
                  <For each={inLane(state)}>{(t) => <TicketCard ticket={t} />}</For>
                </Column>
              </Scroll>
            )}
          </For>
        </Lanes>
      </Column>
    </Page>
  )
}

/** The blocks of a milestone alone, for the widgets. */
export const milestoneBlocks = (id: string) => ticketsOf(id).map(blockOf)
