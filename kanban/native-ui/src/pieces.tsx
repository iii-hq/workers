/** What Pulse, the Timeline and a ticket are made of: a project's ring, a milestone, what waits, who works, when it lands. */

import {
  Avatar,
  Blocks,
  Button,
  Card,
  Chart,
  Column,
  For,
  type Hue,
  Icon,
  type JSX,
  Meter,
  Pin,
  Ring,
  Road,
  Row,
  Show,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { openTicket } from './actions'
import { lead, quickAnswers } from './asks'
import { personOf } from './derived'
import type { Counts, Milestone, Need, Part, ProjectRow, Working } from './overview'
import { PARTS } from './overview'
import {
  arcsOf,
  blocksOf,
  type Curve,
  endWords,
  type Health,
  hueOfProject,
  milestoneHealth,
  needTitle,
  partsOf,
  percentOf,
  projectHealth,
} from './progress'
import { projectRow, when } from './pulse'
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

/** How long ago, kept by the host: too small to pull the eye. */
export const Since = (props: { at: number | null }) => (
  <Show when={props.at}>
    <Timestamp at={props.at as number} style="short" role="codeSmall" tone="muted" />
  </Show>
)

export const nameOfPerson = (id: string) => (id ? personOf(id).name : 'An agent')

export const Person = (props: { id: string; size: number }) => (
  <Avatar
    name={nameOfPerson(props.id)}
    icon={props.id === 'user' ? 'user-round' : 'bot'}
    hue={personOf(props.id).hue}
    size={props.size}
    shape="circle"
  />
)

// ── For you ─────────────────────────────────────────────────────────────────

/** A question with its answers a touch away; one that needs more than a touch is answered on its ticket. */
export function AskCard(props: { need: Need; hue?: Hue }) {
  const n = () => props.need
  const ask = () => n().ask
  const id = () => ask()?.id ?? ''
  const told = () => said().get(id())
  const going = () => sending().get(id())
  const options = () => {
    const a = ask()
    return (!n().more && a && quickAnswers(a)) || []
  }
  const send = (label: string) => {
    const a = ask()
    if (a) void answer(a, n().ticket.key, [{ header: a.items[0].header, choice: label }], label)
  }
  return (
    <Card
      testTag={`ask-${n().ticket.key}`}
      tone={told() ? 'default' : 'attention'}
      gap={8}
      onPress={() => void openTicket(n().ticket.key)}
    >
      <Row gap={7}>
        <Show when={props.hue}>{(hue: () => Hue) => <Square hue={hue()} />}</Show>
        <Text role="small" tone="secondary" weight={1} maxLines={1}>
          {told() ? `You said ${told()}` : needTitle(n(), nameOfPerson(n().who), when().today)}
        </Text>
        <Since at={n().at} />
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
        <Row gap={6}>
          <For
            each={options()}
            fallback={
              <Button testTag="answer-on-ticket" small kind="soft" onPress={() => void openTicket(n().ticket.key)}>
                Answer it
              </Button>
            }
          >
            {(o, i) => (
              <Button
                testTag={`answer-${i()}`}
                weight={1}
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
export const WaitCard = (props: { need: Need; hue?: Hue; weight?: number; act?: boolean }) => (
  <Card
    testTag={`wait-${props.need.ticket.key}`}
    gap={6}
    weight={props.weight}
    height={props.weight ? -1 : undefined}
    onPress={() => void openTicket(props.need.ticket.key)}
  >
    <Row gap={7}>
      <Show when={props.hue}>{(hue: () => Hue) => <Square hue={hue()} />}</Show>
      <Text role="small" tone="secondary" weight={1} maxLines={1}>
        {needTitle(props.need, nameOfPerson(props.need.who), when().today)}
      </Text>
      <Since at={props.need.at} />
    </Row>
    <Text maxLines={2}>{lead(props.need.title).ask}</Text>
    <Show when={props.act}>
      <Column weight={1} justify="end">
        <Row>
          <Button testTag="act" small kind="soft" onPress={() => void openTicket(props.need.ticket.key)}>
            {ACTS[props.need.kind]}
          </Button>
        </Row>
      </Column>
    </Show>
  </Card>
)

/** The colour of the project something belongs to. */
export const hueIn = (projectId: string | null): Hue => hueOfProject(projectRow(projectId))

// ── A project's ring ────────────────────────────────────────────────────────

/** What is done, inside, and its milestones around it. An arc picked is told in the middle. */
export function ProjectRing(props: {
  project: ProjectRow
  size: number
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
      arcs={arcsOf(p().milestones, when())}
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

/** Its number, a block for each ticket, and where it is between its start, today, the day it is due and the one it lands. */
export function MilestoneCard(props: {
  milestone: Milestone
  hue: Hue
  roomy: boolean
  selected?: boolean
  onPress?: () => void
}) {
  const m = () => props.milestone
  const blocks = () => blocksOf(m())
  const over = () => m().state === 'completed'
  const due = () => (m().due === null ? '' : `Due ${endWords(when(), m().due as number)}`)
  const lands = () => (m().lands === null ? '' : `Lands ${endWords(when(), m().lands as number)}`)
  const health = () => milestoneHealth(m(), when())
  const count = () => `${m().counts.done} of ${m().counts.total}`
  return (
    <Card testTag={`ms-${m().id}`} gap={10} selected={props.selected} onPress={props.onPress}>
      <Row gap={10}>
        <Pin n={m().n} hue={props.hue} />
        <Row gap={10} weight={1}>
          <Text role="strong" maxLines={1}>
            {m().name}
          </Text>
          <Text role="small" tone="muted" maxLines={1} visible={props.roomy}>
            {count()}
          </Text>
        </Row>
        <How health={health()} />
      </Row>
      <Show
        when={blocks()}
        fallback={
          <Show when={m().counts.total}>
            <Bar counts={m().counts} hue={props.hue} />
          </Show>
        }
      >
        {(items: () => NonNullable<ReturnType<typeof blocksOf>>) => (
          <Blocks
            testTag={`blocks-${m().id}`}
            label={`${m().name}, ${count()} done`}
            size={props.roomy ? 'square' : 'line'}
            side={props.roomy ? (items().length > 40 ? 14 : over() ? 16 : 22) : undefined}
            hue={props.hue}
            items={items()}
            onSelect={(id: string) => {
              const t = m().tickets?.find((x) => x.id === id)
              if (t) void openTicket(t.key)
            }}
          />
        )}
      </Show>
      <Show when={!over() && (due() || lands())}>
        <Road
          testTag={`road-${m().id}`}
          label={[due(), lands(), health().text].filter(Boolean).join(', ')}
          hue={props.hue}
          from={m().start ?? undefined}
          due={m().due ?? undefined}
          lands={m().lands ?? undefined}
          words={{ ...(props.roomy && { now: 'Today' }), due: due(), lands: lands() }}
        />
      </Show>
    </Card>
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
  const w = () => props.work
  const plan = () => w().plan
  return (
    <Row gap={10}>
      <Person id={w().who} size={28} />
      <Column weight={1} gap={0}>
        <Text
          testTag={`work-${w().ticket.key}`}
          role="small"
          tone="default"
          maxLines={1}
          onPress={() => void openTicket(w().ticket.key)}
        >
          {w().doing || w().ticket.title}
        </Text>
        <Row gap={6}>
          <Show when={props.project && projectRow(w().project_id)}>
            {(p: () => ProjectRow) => <Square hue={hueOfProject(p())} size={8} />}
          </Show>
          <Text role="small" tone="muted" maxLines={1}>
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
            label={`Step ${Math.min(p().done + 1, p().total)} of ${p().total}`}
            hue="none"
            items={Array.from({ length: Math.min(p().total, 24) }, (_, i) => ({
              state: i < p().done ? 'done' : i === p().done && p().doing ? 'doing' : 'todo',
            }))}
          />
        )}
      </Show>
      <Row width={30} justify="end">
        <Since at={w().since} />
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

export const Loading = () => <Spinner testTag="pulse-loading" padding={32} />
