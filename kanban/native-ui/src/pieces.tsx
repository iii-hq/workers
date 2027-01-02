/** What Pulse, the Timeline and a ticket are made of: a project's ring, a milestone, what waits, who works, when it lands. */

import {
  Avatar,
  type Block,
  Blocks,
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  For,
  type Hue,
  Icon,
  IconButton,
  type JSX,
  Meter,
  type NodeRef,
  Pin,
  Ring,
  Road,
  Row,
  Show,
  Spinner,
  Text,
  useContext,
} from '@iii-dev/native-ui'
import { useOpenTicket } from './actions'
import { BETWEEN, lead, quickAnswers, sharesOf } from './asks'
import { personOf } from './derived'
import { yields } from './format'
import { milestoneMenu } from './milestones'
import type { Counts, Milestone, Need, Part, ProjectRow, Working } from './overview'
import { PARTS } from './overview'
import {
  arcsOf,
  blocksOf,
  type Curve,
  endWords,
  type Health,
  hueOfProject,
  milestoneSaid,
  milestoneWords,
  needBrief,
  needTitle,
  needWords,
  partsOf,
  percentOf,
  projectHealth,
  type When,
} from './progress'
import { OwnProject, projectRow, when } from './pulse'
import { planBlocks, planWords } from './rows'
import { holderIcon, signed } from './state'
import { Ago, EDGE, isWide, room } from './ui'
import { answer, refused, said, sending } from './waiting'

export const PART_NAMES: Record<Part, string> = {
  done: 'Done',
  review: 'In review',
  doing: 'In progress',
  todo: 'To do',
}

/** The colour of a project beside its name, or of a state. */
export const Square = (props: { hue: Hue; label?: string; size?: number; state?: Part }) => (
  <Blocks
    label={props.label ?? ''}
    size="square"
    side={props.size ?? 10}
    hue={props.hue}
    items={[{ state: props.state ?? 'done' }]}
  />
)

/** What a tile is about, and a few words after it. */
/** Around a card whose first line ends in a button of 36: its words stand where the others' do. */
export const HEAD_BUTTON: [number, number, number, number] = [8, 8, 14, 14]

export const Title = (props: { children: string; note?: string | number | null; end?: JSX.Element }) => (
  <Row gap={7}>
    <Text role="smallStrong" maxLines={1}>
      {props.children}
    </Text>
    <Text role="small" tone="muted" maxLines={1} weight={1}>
      {String(props.note ?? '')}
    </Text>
    {props.end}
  </Row>
)

export const How = (props: { health: Health }) => (
  <Row gap={6}>
    <Icon name={props.health.icon} size={14} tone={props.health.tone} />
    <Text role="small" tone={props.health.tone} maxLines={1}>
      {props.health.text}
    </Text>
  </Row>
)

/** `owner`: on a team's board, whose agent it is. */
export const nameOfPerson = (id: string, owner?: string | null) => (id ? signed(id, owner) : 'An agent')

export const Person = (props: { id: string; owner?: string | null; size: number }) => (
  <Avatar
    name={nameOfPerson(props.id, props.owner)}
    icon={props.id ? holderIcon(props.id) : 'bot'}
    hue={personOf(props.id).hue}
    size={props.size}
    shape="circle"
  />
)

// ── For you ─────────────────────────────────────────────────────────────────

/** Inside a card of what waits: in the side column of a wide window, or across a phone's. */
const inside = () => (isWide() ? 296 : room() - EDGE * 2 - 28)

/** What stands over it, whole: shorter where the card is narrow, beside its project's colour and since when it waits. */
const Over = (props: { need: Need; width: number; told?: string }) => {
  const who = () => nameOfPerson(props.need.who, props.need.owner)
  const whole = () => needTitle(props.need, who(), when().today)
  return (
    <Text role="small" tone="secondary" weight={1} maxLines={1} a11yLabel={props.told ? undefined : whole()}>
      {props.told
        ? `You said ${props.told}`
        : needBrief(props.need, who(), when().today, Math.floor((props.width - 53) / 6.6))}
    </Text>
  )
}

/** A question with its answers a touch away; one that needs more than a touch is answered on its ticket. */
export function AskCard(props: { need: Need; hue?: Hue; width?: number }) {
  const openTicket = useOpenTicket()
  const n = () => props.need
  const ask = () => n().ask
  const id = () => ask()?.id ?? ''
  const told = () => said().get(id())
  const going = () => sending().get(id())
  const width = () => props.width ?? inside()
  const shares = createMemo(() => {
    const a = ask()
    const quick = !n().more && a && quickAnswers(a)
    return quick ? sharesOf(quick, width()) : null
  })
  const options = () => (shares() && ask()?.items[0].options) || []
  const send = (label: string) => {
    const a = ask()
    if (a) void answer(a, n().ticket.key, [{ header: a.items[0].header, choice: label }], label)
  }
  return (
    <Card
      testTag={`ask-${n().ticket.key}`}
      tone={told() ? 'default' : 'attention'}
      gap={8}
      onPress={() => openTicket(n().ticket.key)}
    >
      <Row gap={7}>
        <Show when={props.hue}>{(hue: () => Hue) => <Square hue={hue()} />}</Show>
        <Over need={n()} width={width()} told={told()} />
        <Ago at={n().at} />
      </Row>
      <Text role="strong" maxLines={3}>
        {lead(n().title).ask}
      </Text>
      <Show when={refused().get(id())}>
        {(why: () => string) => (
          <Text testTag="refused" role="small" tone="danger">
            {why()}
          </Text>
        )}
      </Show>
      <Show when={!told()}>
        <Row gap={BETWEEN}>
          <For
            each={options()}
            fallback={
              <Button testTag="answer-on-ticket" small kind="soft" onPress={() => openTicket(n().ticket.key)}>
                Answer it
              </Button>
            }
          >
            {(o, i) => (
              <Button
                testTag={`answer-${i()}`}
                weight={shares()?.[i()] ?? 1}
                small
                kind={o.recommended ? 'primary' : 'soft'}
                loading={going() === o.label}
                enabled={!going()}
                onPress={() => send(o.label)}
              >
                {o.label}
              </Button>
            )}
          </For>
        </Row>
      </Show>
    </Card>
  )
}

const ACTS: Record<Need['kind'], string> = { ask: 'Answer', ready: 'Check', yours: 'Open' }

/** Another thing that waits, small: what it is, and its ticket behind it. */
export function WaitCard(props: { need: Need; hue?: Hue; weight?: number; act?: boolean; width?: number }) {
  const openTicket = useOpenTicket()
  return (
    <Card
      testTag={`wait-${props.need.ticket.key}`}
      gap={6}
      weight={props.weight}
      height={props.weight ? -1 : undefined}
      onPress={() => openTicket(props.need.ticket.key)}
    >
      <Row gap={7}>
        <Show when={props.hue}>{(hue: () => Hue) => <Square hue={hue()} />}</Show>
        <Over need={props.need} width={props.width ?? inside()} />
        <Ago at={props.need.at} />
      </Row>
      <Text maxLines={2}>{lead(props.need.title).ask}</Text>
      <Show when={props.act}>
        <Column weight={1} justify="end">
          <Row>
            <Button testTag="act" small kind="soft" onPress={() => openTicket(props.need.ticket.key)}>
              {ACTS[props.need.kind]}
            </Button>
          </Row>
        </Column>
      </Show>
    </Card>
  )
}

/** A question with its answers, or a small card. `plain`: without its project's colour. `width`: inside it, in dp. */
export const NeedCard = (props: { need: Need; plain?: boolean; act?: boolean; width?: number }) => {
  const hue = () => (props.plain ? undefined : hueIn(props.need.project_id))
  return (
    <Show when={props.need.kind === 'ask'} fallback={<WaitCard {...props} hue={hue()} />}>
      <AskCard need={props.need} hue={hue()} width={props.width} />
    </Show>
  )
}

/** What waits, one under the other: the first ones, and a line for the rest, which a touch unfolds. */
export function Needs(props: { needs: readonly Need[]; first?: number; plain?: boolean; width?: number }) {
  const [all, setAll] = createSignal(false)
  const first = () => props.first ?? 1
  const rest = () => props.needs.slice(first())
  const card = (n: Need) => <NeedCard need={n} plain={props.plain} width={props.width} />
  return (
    <>
      <For each={props.needs.slice(0, first())}>{card}</For>
      <Show when={rest().length > 0}>
        <Row gap={8} padding={[0, 2]}>
          <Row gap={4} visible={!props.plain}>
            <For each={[...new Set(rest().map((n) => hueIn(n.project_id)))].slice(0, 4)}>
              {(hue) => <Square hue={hue} />}
            </For>
          </Row>
          <Text
            testTag="you-more"
            role="small"
            tone="secondary"
            weight={1}
            maxLines={1}
            padding={[8, 0]}
            onPress={() => setAll(!all())}
          >
            {`${rest().length} more: ${needWords(rest())}`}
          </Text>
          <Icon name={all() ? 'chevron-down' : 'chevron-right'} size={16} tone="muted" />
        </Row>
        <Show when={all()}>
          <For each={rest()}>{card}</For>
        </Show>
      </Show>
    </>
  )
}

/** The colour of the project something belongs to. */
export const hueIn = (projectId: string | null): Hue => hueOfProject(projectRow(projectId))

// ── A project's ring ────────────────────────────────────────────────────────

/** What is done, inside, and its milestones around it. An arc picked is told in the middle. */
export function ProjectRing(props: {
  project: ProjectRow
  size: number
  /** On Home, where no answer is the one on screen. */
  when?: When
  /** The arcs' numbers, and an arc that can be picked. */
  picked?: string | null
  onPick?: (id: string | null) => void
  detail?: boolean
}) {
  const p = () => props.project
  const one = () => p().milestones.find((m) => m.id === props.picked)
  const counts = () => one()?.counts ?? p().counts
  return (
    <Ring
      testTag={`ring-${p().id}`}
      label={`${p().name}, ${p().counts.done} of ${p().counts.total} done, ${projectHealth(p()).text}`}
      parts={partsOf(counts())}
      total={Math.max(1, counts().total)}
      arcs={arcsOf(p().milestones, props.when ?? when())}
      hue={hueOfProject(p())}
      text={String(one() ? counts().done : percentOf(counts()))}
      unit={one() ? `/${counts().total}` : '%'}
      detail={
        props.detail === false
          ? undefined
          : (one()?.name ?? `${counts().done} of ${counts().total}${props.onPick ? ' done' : ''}`)
      }
      size={props.size}
      numbers={!!props.onPick}
      selected={props.picked ?? undefined}
      onSelect={props.onPick}
    />
  )
}

/** What each part is called and how many tickets it has. */
export function Legend(props: { counts: Counts; hue: Hue; two?: boolean }) {
  const entry = (part: Part) => (
    <Row gap={9} weight={props.two ? 1 : undefined}>
      <Square hue={props.hue} size={12} state={part} />
      <Text role="small" tone="secondary" weight={1} maxLines={1}>
        {PART_NAMES[part]}
      </Text>
      <Text role="smallStrong">{String(props.counts[part])}</Text>
    </Row>
  )
  return (
    <Show when={props.two} fallback={<Column gap={10}>{PARTS.map(entry)}</Column>}>
      <Column gap={12}>
        <Row gap={24}>{PARTS.slice(0, 2).map(entry)}</Row>
        <Row gap={24}>{PARTS.slice(2).map(entry)}</Row>
      </Column>
    </Show>
  )
}

// ── A milestone ─────────────────────────────────────────────────────────────

/**
 * Its number, a block for each ticket, and where it is between its start, today, the day it is due and the one it
 * lands. `brief`: without its dates, over the board.
 */
export function MilestoneCard(props: {
  milestone: Milestone
  hue: Hue
  roomy: boolean
  brief?: boolean
  selected?: boolean
  weight?: number
  width?: number
  onPress?: () => void
}) {
  const m = () => props.milestone
  const words = createMemo(() => milestoneSaid(m(), when()))
  const squares = () => props.roomy && !props.brief
  const picked = () => (props.selected ? ', picked' : '')
  const alone = !!useContext(OwnProject)
  let dots: NodeRef | undefined
  return (
    <Card
      testTag={`ms-${m().id}`}
      gap={props.brief ? 10 : 4}
      padding={props.brief ? [14, 12] : HEAD_BUTTON}
      weight={props.weight}
      width={props.width}
      selected={props.selected}
      a11yLabel={props.brief ? `${milestoneWords(m(), when())}${picked()}` : undefined}
      onPress={props.onPress}
      onLongPress={() => void milestoneMenu(m().id, null, alone)}
    >
      <Row gap={props.brief ? 6 : 10}>
        <Pin n={m().n} hue={props.hue} />
        <Row gap={10} weight={1}>
          <Text
            role="strong"
            weight={yields(m().name, room() >= 1240 ? 30 : 16)}
            maxLines={1}
            a11yLabel={props.selected ? `${m().name}${picked()}` : undefined}
          >
            {m().name}
          </Text>
          <Text role="small" tone="muted" maxLines={1} visible={squares()}>
            {words().count}
          </Text>
        </Row>
        <How health={words().health} />
        <IconButton
          testTag={`ms-menu-${m().id}`}
          visible={!props.brief}
          ref={(node) => {
            dots = node
          }}
          icon="ellipsis"
          label={`${m().name}: change it`}
          tone="muted"
          onPress={() => void milestoneMenu(m().id, dots, alone)}
        />
      </Row>
      <Column gap={10} padding={[0, props.brief ? 0 : 6, 0, 0]}>
        <Tickets
          milestone={m()}
          hue={props.hue}
          side={squares() ? (m().counts.total > 40 ? 14 : m().state === 'completed' ? 16 : 22) : undefined}
          height={props.brief ? 16 : undefined}
          opens={!props.brief}
        />
        <Show when={!props.brief && words().road}>
          <Road
            testTag={`road-${m().id}`}
            label={words().road}
            hue={props.hue}
            from={m().start ?? undefined}
            due={m().due ?? undefined}
            lands={m().lands ?? undefined}
            words={{ ...(props.roomy && { now: 'Today' }), due: words().due, lands: words().lands }}
          />
        </Show>
      </Column>
    </Card>
  )
}

/** The tickets of a milestone, a block each, or a bar where they are too many. `side`: squares, not one line. */
export function Tickets(props: { milestone: Milestone; hue: Hue; side?: number; height?: number; opens?: boolean }) {
  const openTicket = useOpenTicket()
  const m = () => props.milestone
  const open = (id: string) => {
    const t = m().tickets?.find((x) => x.id === id)
    if (t) openTicket(t.key)
  }
  return (
    <Show
      when={blocksOf(m())}
      fallback={
        <Show when={m().counts.total}>
          <Bar counts={m().counts} hue={props.hue} />
        </Show>
      }
    >
      {(items: () => Block[]) => (
        <Blocks
          testTag={`blocks-${m().id}`}
          label={milestoneSaid(m(), when()).label}
          size={props.side ? 'square' : 'line'}
          side={props.side}
          height={props.height}
          hue={props.hue}
          items={items()}
          onSelect={props.opens ? open : undefined}
        />
      )}
    </Show>
  )
}

/** How far something is, as one bar. */
export function Bar(props: { counts: Counts; hue: Hue; height?: number }) {
  const parts = () => partsOf(props.counts)
  return (
    <Meter
      thickness={props.height ?? 6}
      values={parts().map((p) => p.value)}
      states={parts().map((p) => p.state)}
      hues={parts().map(() => props.hue)}
      labels={parts().map((p) => PART_NAMES[p.state as Part])}
      max={Math.max(1, props.counts.total)}
    />
  )
}

// ── Who works ───────────────────────────────────────────────────────────────

/** Who works now, at what, and how far its plan is when it wrote one. */
export function WorkRow(props: { work: Working; project?: boolean }) {
  const openTicket = useOpenTicket()
  const w = () => props.work
  const plan = () => w().plan
  return (
    <Row gap={10}>
      <Person id={w().who} owner={w().owner} size={28} />
      <Column weight={1} gap={0}>
        <Text
          testTag={`work-${w().ticket.key}`}
          role="small"
          tone="default"
          maxLines={1}
          onPress={() => openTicket(w().ticket.key)}
        >
          {w().doing || w().ticket.title}
        </Text>
        <Row gap={6}>
          <Show when={props.project && projectRow(w().project_id)}>
            {(p: () => ProjectRow) => <Square hue={hueOfProject(p())} size={8} />}
          </Show>
          {/* With the line over it, the row's whole height is touched. */}
          <Text role="small" tone="muted" maxLines={1} onPress={() => openTicket(w().ticket.key)}>
            {(props.project ? projectRow(w().project_id)?.name : w().doing && w().ticket.title) || w().ticket.key}
          </Text>
        </Row>
      </Column>
      <Show when={plan()}>
        {(p: () => NonNullable<Working['plan']>) => (
          <Blocks
            testTag={`plan-${w().ticket.key}`}
            width={props.project ? 96 : 56}
            height={8}
            label={planWords(p())}
            hue="none"
            items={planBlocks(p())}
          />
        )}
      </Show>
      <Row width={30} justify="end">
        <Ago at={w().since} />
      </Row>
    </Row>
  )
}

// ── Will it land? ───────────────────────────────────────────────────────────

/** Every ticket there was and the ones done, by day, then on at this pace to the day it lands. */
export function Landing(props: {
  curve: Curve
  project: ProjectRow
  due: number | null
  lands: number | null
  height: number
}) {
  const c = () => props.curve
  const p = () => props.project
  const last = () => c().scope.length - 1
  const lands = () => (props.lands === null ? '' : endWords(when(), props.lands))
  const day = (at: number) => c().at(when().calendar.endsAt(at))
  return (
    <Chart
      testTag="landing"
      a11yLabel={`${p().counts.done} of ${p().counts.total} done${lands() && `, lands ${lands()}`}`}
      kind="area"
      height={props.height}
      series={[c().scope, c().done]}
      hues={['none', hueOfProject(p())]}
      tones={['secondary', null]}
      min={0}
      ahead={c().scopeAhead.length ? [c().scopeAhead, c().ahead] : undefined}
      cone={c().low.length ? { series: 1, low: c().low, high: c().high } : undefined}
      endLabels={[`${c().scope[last()]} in all`, `${c().done[last()]} done`]}
      marks={[
        ...(props.due === null ? [] : [{ x: day(props.due), series: 0, kind: 'due' as const }]),
        ...(props.lands === null
          ? []
          : [
              {
                x: day(props.lands),
                series: 0,
                kind: 'lands' as const,
                tone: (props.due !== null && props.lands > props.due ? 'attention' : 'success') as 'attention',
                label: lands(),
              },
            ]),
      ]}
      axes
      yLabels={false}
      ticks={c().ticks}
      labels={c().labels}
    />
  )
}

export const Loading = (props: { tag?: string }) => (
  <Row justify="center" padding={32}>
    <Spinner testTag={props.tag ?? 'pulse-loading'} />
  </Row>
)
