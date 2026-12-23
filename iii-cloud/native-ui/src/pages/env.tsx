/** One environment: the moment on a phone and a fold, its whole day on a desk. */

import {
  type Accessor,
  Button,
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  type Hue,
  IconButton,
  iii,
  type JSX,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  StatusDot,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { page } from '../actions'
import type { Env } from '../model/api'
import { inOrder } from '../model/versions'
import { bytes, lasting, why } from '../model/words'
import { now, toast, useWorld, type World } from '../store'
import { MomentLine } from '../ui/clock'
import { Gate } from '../ui/gate'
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
  Walk,
  WorkersNow,
} from '../ui/moment'
import { Each, EnvTag, huesOf, room, Silence } from '../ui/parts'
import { EnvRow } from './home'

export function EnvPage(props: { params: JsonObject }) {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  const hue = createMemo(() => huesOf(world.projects()))
  const env = createMemo(() => world.env(id()))
  const first = typeof props.params.at === 'number' ? props.params.at : null
  const copy = async (url: string) => {
    try {
      await iii.clipboard.writeText(url)
      toast('Copied its address')
    } catch (e) {
      toast(`Couldn’t copy it: ${why(e)}`, 'error')
    }
  }
  const actions = (): JSX.Element => (
    <>
      <Show when={env()?.url}>
        {(url) => <IconButton testTag="copy" icon="link" label="Copy its address" onPress={() => void copy(url())} />}
      </Show>
      <Show when={env() && page(world.look().value?.url, env() as Env)}>
        {(url) => (
          <IconButton
            testTag="console"
            icon="external-link"
            label="Open in iii cloud"
            onPress={() => void iii.openUrl(url()).catch(() => undefined)}
          />
        )}
      </Show>
    </>
  )
  return (
    <Page
      testTag="env"
      title={env()?.project ?? 'iii cloud'}
      subtitle={env()?.name ?? null}
      actions={actions()}
      top={<Silence world={world} />}
    >
      <Gate world={world}>
        <Show
          when={env()}
          keyed={false}
          fallback={
            <EmptyState
              testTag="gone"
              icon="box"
              title="It isn’t here any more"
              description="This environment was deleted, or you can’t open it."
            />
          }
        >
          {(e: Accessor<Env>) => (
            <Show
              when={room() === 'desk'}
              fallback={<MomentView world={world} env={e} hue={() => hue()(e().projectId)} at={first} />}
            >
              <Row weight={1} align="stretch">
                <Tree world={world} hue={hue()} selected={id()} onSelect={setId} />
                <Divider vertical />
                <DeskView world={world} env={e} hue={() => hue()(e().projectId)} at={first} />
              </Row>
            </Show>
          )}
        </Show>
      </Gate>
    </Page>
  )
}

/** How much of the day a page shows, by the room it has. */
const HOURS = { phone: [3, 24], fold: [3, 6, 24], desk: [3, 6, 12, 24] } as const

function HoursPick(props: { place: Place }) {
  const hours = (): readonly number[] => HOURS[room()]
  return (
    <Segmented
      testTag="hours"
      compact
      width={66 * hours().length}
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
        <Text role="small" tone="muted" maxLines={1} weight={1}>
          {`${lasting(now() - at())} ago`}
        </Text>
        <Button testTag="to-now" kind="ghost" small onPress={() => props.place.setAt(null)}>
          Now
        </Button>
      </Row>
    )}
  </Show>
)

/** One column: how it is, its day, what was true at the moment, then what a person can do, always in reach. */
export function MomentView(props: {
  world: World
  env: Accessor<Env>
  hue: Accessor<Hue>
  at?: number | null
  named?: boolean
}) {
  /** A page to itself on a fold: the moment is read beside the workers, under the whole day. */
  const wide = () => room() === 'fold' && !props.named
  const p = usePlaceOf(props.world, props.env, props.hue, { at: props.at }, wide)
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
      <Scroll weight={1}>
        <Column gap={18} padding={[16, 16, 24, 16]}>
          <Show when={props.named}>
            <Row gap={8} align="center">
              <StatusDot hue={p.hue()} />
              <Text role="strong" maxLines={1}>
                {p.env().project}
              </Text>
              <EnvTag env={p.env()} />
            </Row>
          </Show>
          <StateLine place={p} />
          <Show
            when={!empty()}
            fallback={
              <Text tone="muted" testTag="never">
                {p.env().branch
                  ? `Push to ${p.env().branch}, and its first version goes up here.`
                  : 'Its first version shows here when it goes up.'}
              </Text>
            }
          >
            <Column gap={6}>
              <Row align="center" gap={12} justify="spaceBetween">
                <MomentLine at={p.at()} every={p.bars().every} onNow={() => p.setAt(null)} />
                <HoursPick place={p} />
              </Row>
              <DayMarks place={p} />
              <RequestsChart place={p} height={wide() ? 160 : 112} />
              <Show when={group()}>
                {(g) => (
                  <Column gap={4} padding={[8, 0, 0, 0]}>
                    <Text role="small" tone="muted" maxLines={1}>
                      {memoryTitle(g())}
                    </Text>
                    <MemoryChart place={p} group={g()} height={56} />
                  </Column>
                )}
              </Show>
              <Show when={wide() && problemsText(p)}>
                {(text) => (
                  <Column gap={4} padding={[8, 0, 0, 0]}>
                    <Text role="small" tone="muted" maxLines={1}>
                      {`${text()} in the log`}
                    </Text>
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
      <Show when={hasSteps(p)}>
        <Divider />
        <Column padding={[12, 16]}>
          <Steps place={p} />
        </Column>
      </Show>
    </Column>
  )
}

/** Every project and environment down the side: the next one is a tap away. */
export function Tree(props: {
  world: World
  hue: (id: string) => Hue
  selected: string
  onSelect: (id: string) => void
}) {
  return (
    <Scroll width={248} testTag="tree">
      <Column gap={14} padding={[16, 8]}>
        <Each of={props.world.projects()} id={(p) => p.id} first={5} step={3}>
          {(project) => (
            <Column>
              <Row gap={8} align="center" padding={[4, 12]}>
                <StatusDot hue={props.hue(project().id)} />
                <Text role="smallStrong" maxLines={1}>
                  {project().name}
                </Text>
              </Row>
              <Each of={inOrder(project().envs)} id={(e) => e.id}>
                {(e) => (
                  <EnvRow
                    env={e()}
                    world={props.world}
                    selected={e().id === props.selected}
                    onPress={() => props.onSelect(e().id)}
                  />
                )}
              </Each>
            </Column>
          )}
        </Each>
      </Column>
    </Scroll>
  )
}

/** The width of what names each row, so that every chart begins at one place. */
const NAMES = 148

function DayRow(props: { title: string; value?: string | null; children: JSX.Element; testTag?: string }) {
  return (
    <Row gap={16} align="center" testTag={props.testTag}>
      <Column width={NAMES} gap={2}>
        <Text role="smallStrong" maxLines={1}>
          {props.title}
        </Text>
        <Text role="small" tone="muted" maxLines={2} visible={!!props.value}>
          {props.value ?? ''}
        </Text>
      </Column>
      <Column weight={1}>{props.children}</Column>
    </Row>
  )
}

/** A desk has room for all of it: every row of the day on one clock, and the moment beside them. */
function DeskView(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; at?: number | null }) {
  const p = usePlaceOf(props.world, props.env, props.hue, { at: props.at })
  const groups = () => p.groups().value ?? []
  const quick = createMemo(() => quickShare(p.bars()))
  return (
    <Show
      when={p.env().current}
      fallback={
        <Column weight={1} padding={24} gap={12}>
          <StateLine place={p} large />
          <Text tone="muted" testTag="never">
            {p.env().branch
              ? `Push to ${p.env().branch}, and its first version goes up here.`
              : 'Its first version shows here when it goes up.'}
          </Text>
          <Steps place={p} />
        </Column>
      }
    >
      <Scroll weight={1} testTag="day">
        <Column gap={20} padding={[20, 24]}>
          <Row gap={16} align="start">
            <Column weight={1}>
              <StateLine place={p} />
            </Column>
            <HoursPick place={p} />
          </Row>
          <DayRow title="Changes" value={p.deployments().error ? 'Couldn’t be read' : null}>
            <DayMarks place={p} />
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
                  a11yLabel="The share of requests answered within 0.3 seconds"
                />
              </DayRow>
            )}
          </Show>
          <For each={groups()}>
            {(g) => (
              <DayRow title={g.name} value={`${g.workers.join(', ')}${g.limit ? `, ${bytes(g.limit)}` : ''}`}>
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
      <Column width={348} testTag="panel">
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
