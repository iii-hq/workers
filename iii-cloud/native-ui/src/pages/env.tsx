/** One environment: the moment on a phone and a fold, its whole day on a desk. */

import {
  type Accessor,
  Button,
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  type Hue,
  type JSX,
  type JsonObject,
  Row,
  Scroll,
  Segmented,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Env } from '../model/api'
import { quickHeard } from '../model/heard'
import { sameList } from '../model/same'
import { bytes, firstComes, lasting } from '../model/words'
import { now, useWorld, type World } from '../store'
import { MomentLine } from '../ui/clock'
import { EnvFrame, type Tab } from '../ui/envframe'
import { TREE } from '../ui/envrow'
import { begins, FirstFoot, FirstView, useFirst } from '../ui/first'
import {
  ChangeCard,
  DayAxis,
  DayMarks,
  dayTotals,
  Figures,
  groupToShow,
  hasSteps,
  LogCard,
  MemoryChart,
  memoryTitle,
  type Place,
  ProblemsChart,
  problemsText,
  quickShare,
  quickTotal,
  RequestsChart,
  StateLine,
  Steps,
  usePlaceOf,
  Waits,
  Walk,
  WorkersNow,
} from '../ui/moment'
import { about, low, room, Small } from '../ui/parts'
import { LostOf } from '../ui/until'
import { Deploys } from './deploys'

export function EnvPage(props: { params: JsonObject }) {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  const first = typeof props.params.at === 'number' ? props.params.at : null
  const deploy = typeof props.params.deploy === 'string' ? props.params.deploy : null
  const [tab, setTab] = createSignal<Tab>(props.params.tab === 'deploys' ? 'deploys' : 'now')
  return (
    <EnvFrame testTag="env" world={world} id={id()} tab={tab()} onTab={setTab} onSelect={setId}>
      {(e, hue) => (
        <Show
          when={tab() === 'now'}
          fallback={
            <Show when={e().id} keyed>
              {(_id: string) => <Deploys world={world} env={e} hue={hue} selected={deploy} />}
            </Show>
          }
        >
          <Now world={world} env={e} hue={hue} at={first} />
        </Show>
      )}
    </EnvFrame>
  )
}

/** The moment and the hours a person chose stand over the rooms: a page that is turned is about the same time. */
function Now(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; at: number | null }) {
  const p = usePlaceOf(props.world, props.env, props.hue, { at: props.at }, () => room() !== 'phone')
  return (
    <Show when={room() === 'desk'} fallback={<MomentOf place={p} />}>
      <DeskView place={p} />
    </Show>
  )
}

/** How much of the day a page shows, by the room it has. */
const HOURS = { phone: [3, 24], fold: [3, 6, 24], desk: [3, 6, 12, 24] } as const

function HoursPick(props: { place: Place }) {
  // One chosen where there was more room is still chosen here, and offered.
  const hours = createMemo<readonly number[]>(
    () => [...new Set<number>([...HOURS[room()], props.place.hours()])].sort((a, b) => a - b),
    [],
    { equals: sameList },
  )
  return (
    <Segmented
      testTag="hours"
      compact
      options={hours().map((h) => `${h} h`)}
      selected={hours().indexOf(props.place.hours())}
      onSelect={(i: number) => props.place.setHours(hours()[i] ?? 3)}
    />
  )
}

/** The moment as a clock on a page with room for it. */
const BigTime = (props: { place: Place }) => (
  <Show when={props.place.at()} fallback={<Text role="display">Now</Text>}>
    {(at) => (
      <Row gap={8} align="center" testTag="big-time">
        <Timestamp at={at() === props.place.since() ? at() : props.place.moment().from} style="time" role="display" />
        <Small maxLines={1} weight={1}>
          {`${lasting(now() - at())} ago`}
        </Small>
        <Button testTag="to-now" kind="ghost" small onPress={() => props.place.setAt(null)}>
          Now
        </Button>
      </Row>
    )}
  </Show>
)

/** Nothing serves here yet: what it will be, and the way to put it online; else how its first version comes. */
function Never(props: { place: Place }) {
  const p = () => props.place
  return (
    <Show
      when={begins(p().env(), p().world)}
      fallback={
        <Text tone="muted" testTag="never">
          {firstComes(p().env().branch)}
        </Text>
      }
    >
      <Begins place={p()} />
    </Show>
  )
}
function Begins(props: { place: Place }) {
  const first = useFirst(props.place.world, () => props.place.env())
  return (
    <Column gap={20}>
      <FirstView of={first} />
      {/* Once it has a version, the page's own steps lead to it. */}
      <Show when={!first.version()}>
        <FirstFoot of={first} />
      </Show>
    </Column>
  )
}

/** One column: how it is, its day, what was true at the moment, then what a person can do, always in reach. */
export function MomentView(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; named?: boolean }) {
  return <MomentOf place={usePlaceOf(props.world, props.env, props.hue, {}, () => false)} named={props.named} />
}
function MomentOf(props: { place: Place; named?: boolean }) {
  const p = props.place
  /** A page to itself on a fold: the moment is read beside the workers, under the whole day. */
  const wide = () => room() === 'fold' && !props.named
  const group = createMemo(() => groupToShow(p.groups().value, p.usage().value, p.vitals().value, p.span()))
  const empty = () => !p.env().current
  const Then = () => (
    <>
      <Figures place={p} />
      <ChangeCard place={p} />
      <LogCard place={p} most={6} />
    </>
  )
  return (
    <Column weight={1} testTag="moment-view">
      {/* Its own page says it over everything; beside the others it is said here. */}
      <Show when={props.named}>
        <LostOf world={p.world} envs={[p.env()]} every />
      </Show>
      <Scroll weight={1}>
        <Column gap={18} padding={[16, 16, 24, 16]}>
          <StateLine place={p} beside={props.named} />
          <Waits place={p} />
          {/* What to do about it comes before what happened, where there is no foot to hold it. */}
          <Show when={low() && hasSteps(p)}>
            <Steps place={p} />
          </Show>
          <Show when={!empty()} fallback={<Never place={p} />}>
            <Column gap={6}>
              <Row align="center" gap={12} justify="spaceBetween" wrap={room() === 'phone'}>
                <MomentLine at={p.at()} every={p.bars().every} onNow={() => p.setAt(null)} />
                <HoursPick place={p} />
              </Row>
              {/* Beside a list of all of them it has a little more than half. */}
              <DayMarks place={p} width={about(32, props.named ? 0.55 : 1)} />
              <RequestsChart place={p} height={wide() ? 160 : 112} />
              <Show when={group()}>
                {(g) => (
                  <Column gap={4} padding={[8, 0, 0, 0]}>
                    <Small maxLines={1}>{memoryTitle(g())}</Small>
                    <MemoryChart place={p} group={g()} height={56} />
                  </Column>
                )}
              </Show>
              <Show when={wide() && problemsText(p)}>
                {(text) => (
                  <Column gap={4} padding={[8, 0, 0, 0]}>
                    <Small maxLines={1}>{`${text()} in the log`}</Small>
                    <ProblemsChart place={p} height={36} />
                  </Column>
                )}
              </Show>
              <DayAxis place={p} />
            </Column>
            <Show when={wide()} fallback={<Then />}>
              <Row gap={28} align="start" testTag="both">
                <Column weight={2} gap={18}>
                  <WorkersNow place={p} />
                </Column>
                <Column weight={3} gap={18}>
                  <BigTime place={p} />
                  <Then />
                </Column>
              </Row>
              <Divider />
              <Walk place={p} />
            </Show>
          </Show>
        </Column>
      </Scroll>
      <Show when={!low() && hasSteps(p)}>
        <Divider />
        <Column padding={[12, 16]}>
          <Steps place={p} />
        </Column>
      </Show>
    </Column>
  )
}

/** The width of what names each row, so that every chart begins at one place. */
const NAMES = 148
const PANEL = 348

function DayRow(props: { title: string; value?: string | null; children: JSX.Element; testTag?: string }) {
  return (
    <Row gap={16} align="center" testTag={props.testTag}>
      <Column width={NAMES} gap={2}>
        <Text role="smallStrong" maxLines={1}>
          {props.title}
        </Text>
        <Small maxLines={2} visible={!!props.value}>
          {props.value ?? ''}
        </Small>
      </Column>
      <Column weight={1}>{props.children}</Column>
    </Row>
  )
}

/** A desk has room for all of it: every row of the day on one clock, and the moment beside them. */
function DeskView(props: { place: Place }) {
  const p = props.place
  const groups = () => p.groups().value ?? []
  const quick = createMemo(() => quickShare(p.bars()))
  return (
    <Show
      when={p.env().current}
      fallback={
        <Column weight={1} padding={24} gap={12}>
          <StateLine place={p} />
          <Waits place={p} />
          <Never place={p} />
          <Column width={340}>
            <Steps place={p} />
          </Column>
        </Column>
      }
    >
      <Scroll weight={1} testTag="day">
        <Column gap={20} padding={[20, 24]}>
          <Row gap={16} align="start">
            <Column weight={1} gap={12}>
              <StateLine place={p} />
              <Waits place={p} small />
            </Column>
            <HoursPick place={p} />
          </Row>
          <DayRow title="Changes" value={p.deployments().error ? 'Couldn’t be read' : null}>
            <DayMarks place={p} width={about(TREE + PANEL + NAMES + 16 + 48)} />
          </DayRow>
          <DayRow title="Requests" value={p.bars().asOf === null ? null : dayTotals(p.bars())}>
            <RequestsChart place={p} height={150} />
          </DayRow>
          <Show when={quickTotal(p.bars())}>
            {(q) => (
              <DayRow title="How fast" value={`${q()} within 0.3 s`} testTag="fast">
                <Chart
                  kind="bar"
                  width={-1}
                  height={56}
                  series={quick()}
                  min={0}
                  max={100}
                  unit="%"
                  hues={[p.hue()]}
                  selected={null}
                  a11yLabel={quickHeard(quick())}
                />
              </DayRow>
            )}
          </Show>
          <For each={groups()}>
            {(g) => (
              <DayRow
                title={g.name}
                value={`${g.workers.join(', ')}${g.limit ? `, ${bytes(g.limit)}` : ''}`}
                testTag={`group:${g.name}`}
              >
                <MemoryChart place={p} group={g} height={56} />
              </DayRow>
            )}
          </For>
          <Show when={problemsText(p)}>
            {(text) => (
              <DayRow title="Log problems" value={text()} testTag="log-problems">
                <ProblemsChart place={p} height={40} />
              </DayRow>
            )}
          </Show>
          <DayRow title="">
            <DayAxis place={p} />
          </DayRow>
        </Column>
      </Scroll>
      <Divider vertical />
      <Column width={PANEL} testTag="panel">
        <Scroll weight={1}>
          <Column gap={20} padding={20}>
            <BigTime place={p} />
            <Figures place={p} narrow />
            <ChangeCard place={p} />
            <LogCard place={p} most={6} />
            <WorkersNow place={p} />
          </Column>
        </Scroll>
        <Show when={hasSteps(p)}>
          <Divider />
          <Column padding={16}>
            <Steps place={p} small />
          </Column>
        </Show>
      </Column>
    </Show>
  )
}
