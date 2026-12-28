/** Everything handed to an agent, in every project: who asks, who is at work, and what was seen since. */

import {
  Column,
  Countdown,
  createMemo,
  Divider,
  EmptyState,
  type Hue,
  iii,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusDot,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import {
  type Acted,
  actSays,
  backSince,
  factsOf,
  type Hand,
  headlineOf,
  inTurn,
  isItself,
  isOpen,
  type Numbered,
  proofOf,
  stageOf,
} from '../model/agents'
import { isCounted, lastHours, startOf } from '../model/day'
import { grouped, lasting, many, TOO_OLD, why } from '../model/words'
import { FN, handoffsAsk, now, unseenIn, useRead, useWorld, type World } from '../store'
import { Ask, Goes, lookOf, StageMark, Stretch, useAnswers } from '../ui/agent'
import { DayBars } from '../ui/clock'
import { AllPage } from '../ui/gate'
import { openAgent } from '../ui/hand'
import { Dated, Each, EnvTag, huesOf, room, Small } from '../ui/parts'
import { LostOf } from '../ui/until'

export function AgentsPage() {
  const world = useWorld()
  const hue = createMemo(() => huesOf(world.projects()))
  return (
    <AllPage world={world} testTag="agents" title="Agents">
      <Agents world={world} hue={hue()} />
    </AllPage>
  )
}

/** The way to them from the first page, once there is one: how many ask, and how many are at work. */
export function AgentsRow(props: { world: World }) {
  const all = useRead<readonly Hand[]>(() => (props.world.can(FN.handoffs) ? handoffsAsk : null))
  const head = createMemo(() => headlineOf(all().value ?? []))
  return (
    <Show when={all().value?.length}>
      <Column gap={2} testTag="agents-row">
        <Row gap={8} align="center">
          <Text role="micro" tone="muted" weight={1}>
            AGENTS
          </Text>
          <Text role="smallStrong" onPress={() => void iii.nav.push('agents')} testTag="to-agents">
            See them all
          </Text>
        </Row>
        <Text role="strong" onPress={() => void iii.nav.push('agents')} testTag="agents-said">
          {head().title}
        </Text>
        <Small visible={!!head().detail}>{head().detail}</Small>
      </Column>
    </Show>
  )
}

export function Agents(props: { world: World; hue: (projectId: string) => Hue }) {
  const able = () => props.world.can(FN.handoffs)
  const kept = useRead<readonly Hand[]>(() => (able() ? handoffsAsk : null))
  const all = createMemo(() => inTurn(kept().value ?? []))
  const head = createMemo(() => headlineOf(all()))
  const desk = () => room() === 'desk'
  return (
    <Show
      when={all().length}
      fallback={
        <Show when={kept().value || kept().error || !able()} fallback={<Spinner padding={24} />}>
          <EmptyState
            testTag="no-agents"
            icon="message-circle"
            title={kept().value ? 'Nothing was handed to an agent yet' : 'They can’t be read'}
            description={
              kept().value
                ? 'Where something fails, “Hand to an agent” gives it what you see. What it does shows here.'
                : kept().error
                  ? why(kept().error)
                  : TOO_OLD
            }
          />
        </Show>
      }
    >
      <Scroll weight={1} testTag="agents-list">
        <Column gap={12} padding={desk() ? [24, 28, 32, 28] : [20, 16, 32, 16]}>
          <LostOf world={props.world} envs={[]} inside />
          <Column gap={4} testTag="headline" padding={[0, 0, 4, 0]}>
            <Text role="display" maxLines={2}>
              {head().title}
            </Text>
            <Text role="large" tone="secondary" visible={!!head().detail}>
              {head().detail}
            </Text>
          </Column>
          <Show when={desk()}>
            <Row gap={24}>
              <Small width={LEFT}>What was handed over</Small>
              <Small weight={1}>The last six hours, and when it was at work</Small>
              <Small width={CHANGED}>What it did and changed</Small>
              <Small width={STATE}>Was it seen again</Small>
            </Row>
          </Show>
          <Each of={all()} id={(h) => h.handoff} first={6} step={2}>
            {(h) => (
              <>
                <Divider />
                <Line of={h()} world={props.world} hue={props.hue} />
              </>
            )}
          </Each>
        </Column>
      </Scroll>
    </Show>
  )
}

const watched = (h: Hand) => (h.verify?.seen ? h.verify.seen.to - h.verify.seen.from : 0)
const LEFT = 270
const CHANGED = 280
const STATE = 130

/** One of them: on a desk side by side, elsewhere under each other. */
function Line(props: { of: Hand; world: World; hue: (projectId: string) => Hue }) {
  const answers = useAnswers()
  const h = () => props.of
  const env = () => props.world.env(h().environmentId)
  const hue = () => props.hue(env()?.projectId ?? '')
  const What = () => (
    <Row gap={10} align="start" weight={room() === 'desk' ? undefined : 1}>
      <Column align="start" padding={[2, 0, 0, 0]}>
        <StageMark of={h()} />
      </Column>
      <Column gap={6} weight={1}>
        {/* What was handed over is a line of the log at times: never bold. */}
        <Text maxLines={2} onPress={() => openAgent(h().handoff)} testTag={`hand-of:${h().handoff}`}>
          {h().title}
        </Text>
        <Row gap={8} align="center" wrap>
          <Show
            when={env()}
            fallback={
              <Small>
                {unseenIn(props.world).length ? 'Its environment can’t be read' : 'Its environment isn’t here any more'}
              </Small>
            }
          >
            {(e) => (
              <>
                {/* The dot stays by its name, however long that is. */}
                <Row gap={8} align="center">
                  <StatusDot hue={hue()} />
                  <Text role="small" tone="secondary" maxLines={1} overflow="middle">
                    {e().project}
                  </Text>
                </Row>
                <EnvTag env={e()} />
              </>
            )}
          </Show>
          <Goes of={h()} />
          <Small visible={!h().mine}>Another person’s</Small>
        </Row>
      </Column>
    </Row>
  )
  /** Of what came back when that was, and only of the problem itself: anything else its own page says. */
  const at = () => {
    const v = h().verify
    if (!/back$/.test(stageOf(h()))) return h().since
    return v && !isItself(v) ? null : backSince(h())
  }
  const State = () => (
    <Column gap={2} align={room() === 'desk' ? 'start' : 'end'}>
      <Text role="smallStrong" tone={lookOf(h())[1] === 'danger' ? 'danger' : 'default'} maxLines={1}>
        {lookOf(h())[2]}
      </Text>
      <Small visible={stageOf(h()) === 'not_seen' && !!h().verify?.seen}>{`in ${lasting(watched(h()))}`}</Small>
      <Show
        when={stageOf(h()) === 'watching' && h().verify}
        fallback={
          <Dated
            words={stageOf(h()) === 'not_seen' ? 'At work' : ''}
            at={at()}
            style="relative"
            line={room() !== 'desk'}
          />
        }
      >
        {(v) => (
          <Row gap={4}>
            <Countdown until={v().until} role="small" tone="muted" />
            <Small>left</Small>
          </Row>
        )}
      </Show>
    </Column>
  )
  const Asks = () => (
    <Show when={stageOf(h()) === 'asks'}>
      <Ask of={h()} world={props.world} hue={hue()} answers={answers} brief />
    </Show>
  )
  return (
    <Show
      when={room() === 'desk'}
      fallback={
        <Column gap={10} testTag={`line:${h().handoff}`}>
          <Row gap={12} align="start">
            <What />
            <State />
          </Row>
          <Day of={h()} world={props.world} hue={hue()} />
          <Asks />
        </Column>
      }
    >
      <Row gap={24} align="start" padding={[4, 0]} testTag={`line:${h().handoff}`}>
        <Column width={LEFT}>
          <What />
        </Column>
        <Column weight={1} gap={12}>
          <Day of={h()} world={props.world} hue={hue()} />
          <Asks />
        </Column>
        <Column width={CHANGED}>
          <Did of={h()} />
        </Column>
        <Column width={STATE}>
          <State />
        </Column>
      </Row>
    </Show>
  )
}

/** Its environment's last hours, with the time it was at work under them; nothing for one of another day. */
function Day(props: { of: Hand; world: World; hue: Hue }) {
  const env = () => props.world.env(props.of.environmentId)
  const day = createMemo(() => {
    const e = env()
    return e ? props.world.bars(e) : null
  })
  const bars = createMemo(() => {
    const d = day()
    return d && isCounted(d) ? lastHours(d, 6) : null
  })
  const v = () => props.of.verify
  const to = () => (!isOpen(props.of) ? (props.of.since ?? 0) : v()?.state === 'verifying' ? (v()?.until ?? 0) : now())
  return (
    <Show
      when={bars() && to() > (bars()?.from ?? 0) && bars()}
      fallback={
        // One of another day: its hours aren't among these, so they are said. Elsewhere its row has them.
        <Show when={room() === 'desk' && !isOpen(props.of)}>
          <Column gap={2} testTag="was-at-work">
            <Row gap={4} align="center" wrap>
              <Small>At work</Small>
              <Timestamp at={props.of.startedAt} style="dateTime" role="small" />
              <Small>{`for ${lasting((props.of.since ?? 0) - (props.of.startedAt ?? 0))}`}</Small>
            </Row>
            <Small maxLines={3}>{[proofOf(props.of, now()), factsOf(v(), now())].filter((x) => x).join(' ')}</Small>
          </Column>
        </Show>
      }
    >
      {(b) => {
        const span = () => ({ from: b().from, to: startOf(b(), b().requests.length) })
        return (
          <Column gap={4} testTag="day-of">
            <DayBars bars={b()} hue={props.hue} height={28} at={null} label="The last six hours" />
            <Stretch
              span={span()}
              from={props.of.startedAt ?? 0}
              to={to()}
              done={(Math.min(now(), to()) - (props.of.startedAt ?? 0)) / Math.max(1, to() - (props.of.startedAt ?? 0))}
              tone={stageOf(props.of) === 'asks' ? 'attention' : 'secondary'}
              label="The time it was at work"
            />
          </Column>
        )
      }}
    </Show>
  )
}

const NOT_READ: Numbered = () => null
/** What it did there and what it changed, in two lines at most. */
function Did(props: { of: Hand }) {
  const last = (): Acted | undefined => props.of.acts[0]
  const c = () => props.of.changed
  return (
    <Column gap={4}>
      <Show when={last()}>
        {(a) => (
          <Text role="small" maxLines={2}>
            {actSays(a(), NOT_READ)}
          </Text>
        )}
      </Show>
      <Show when={c()}>
        {(x) => (
          <>
            <Text role="codeSmall" tone="secondary" maxLines={1} overflow="middle" visible={x().files.length > 0}>
              {x().files[0]?.path ?? ''}
            </Text>
            <Small>{`${many(x().count, 'file')}, +${grouped(x().added)} −${grouped(x().removed)}`}</Small>
          </>
        )}
      </Show>
      <Small visible={!last() && !c()}>{isOpen(props.of) ? 'Nothing so far' : 'Nothing'}</Small>
    </Column>
  )
}
