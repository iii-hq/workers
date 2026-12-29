/**
 * Everybody's day: a lane for each environment, taller where more happens,
 * all of them on one clock. A tap on any bar moves the clock in all of them.
 */

import {
  Badge,
  Column,
  createMemo,
  createSignal,
  type Hue,
  type JSX,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Bars, Deployment, Env } from '../model/api'
import {
  beganAt,
  heightOf,
  indexAt,
  isCounted,
  lastHours,
  type State,
  slice,
  startOf,
  stories,
  sum,
  thenSaid,
  WORST,
} from '../model/day'
import { failedText, quietText } from '../model/needs'
import { sameList } from '../model/same'
import { servedAt } from '../model/versions'
import { grouped } from '../model/words'
import { deploymentsAsk, useRead, useWorld, type World } from '../store'
import { Axis, DayBars, MomentLine } from '../ui/clock'
import { briefly } from '../ui/envrow'
import { Gate } from '../ui/gate'
import { openEnv } from '../ui/need'
import { atOrOn, Each, EnvTag, hourOf, huesOf, isLong, Silence, Small, StateMark, toneOf } from '../ui/parts'

/** The environments in the order a person asks about them: the worst first, then the busiest. */
export function worstFirst(envs: readonly Env[], world: World): Env[] {
  return envs
    .map((e) => ({ e, bad: WORST.indexOf(world.state(e)), busy: sum(world.bars(e).requests) }))
    .sort(
      (a, b) =>
        a.bad - b.bad ||
        Number(b.e.production) - Number(a.e.production) ||
        b.busy - a.busy ||
        a.e.id.localeCompare(b.e.id),
    )
    .map(({ e }) => e)
}

export function DayPage() {
  const world = useWorld()
  const hue = createMemo(() => huesOf(world.projects()))
  const [hours, setHours] = createSignal<6 | 24>(24)
  const [at, setAt] = createSignal<number | null>(null)
  const envs = createMemo(() => worstFirst(world.envs(), world), [], { equals: sameList })
  const barsOf = (e: Env) => lastHours(world.bars(e), hours())
  const [chosen, setChosen] = createSignal<string | null>(null)
  const picked = () => envs().find((e) => e.id === chosen()) ?? envs()[0]
  const versions = useRead<readonly Deployment[]>(() => {
    const e = picked()
    return e ? deploymentsAsk(e) : null
  })
  /** Every lane's end, from the first that was counted: they are read minutes apart. */
  const frame = createMemo(() => {
    const counted = envs().map(barsOf).filter(isCounted)
    const [first] = counted
    return first ? { from: first.from, to: startOf(first, first.requests.length), every: first.every } : null
  })
  const news = createMemo(() =>
    stories(
      world.envs().map((env) => {
        const bars = lastHours(world.bars(env), 24)
        const began = beganAt(bars, world.known(env.id).vitals, env)
        return { env, bars, began, failing: world.state(env) === 'failing' }
      }),
      3,
    ),
  )
  const most = createMemo(() => Math.max(1, ...envs().map((e) => sum(barsOf(e).requests))))
  const go = (envId: string, moment: number) => {
    setChosen(envId)
    setAt(moment)
    const f = frame()
    if (f && moment < f.from) setHours(24)
  }
  return (
    <Page
      testTag="day"
      title="Everyone’s day"
      top={<Silence world={world} />}
      actions={
        <Segmented
          testTag="hours"
          compact
          options={['6 h', '24 h']}
          selected={hours() === 6 ? 0 : 1}
          onSelect={(i: number) => setHours(i ? 24 : 6)}
        />
      }
      bottom={
        <Show when={world.ready() && picked()}>
          {(e) => (
            <Then
              env={e()}
              said={thenSaid(
                barsOf(e()),
                envs()
                  .filter((o) => o.id !== e().id && o.current && o.status === 'active')
                  .map(barsOf),
                at(),
              )}
              at={at()}
              served={at() === null ? e().current : servedAt(versions().value ?? [], at() as number)}
              onOpen={() => openEnv(e(), at())}
            />
          )}
        </Show>
      }
    >
      <Gate world={world}>
        <Scroll weight={1}>
          <Column gap={16} padding={[12, 16, 24, 16]}>
            <Show
              when={news().length}
              fallback={
                <Text role="heading" testTag="quiet">
                  {quietText({
                    needs: [],
                    projects: world.projects(),
                    state: world.state,
                    unread: world.unread(),
                    bars: (e) => lastHours(world.bars(e), 24),
                  })}
                </Text>
              }
            >
              <Column gap={8} testTag="stories">
                <Each of={news()} id={(s) => s.key}>
                  {(s) => (
                    <Row gap={6} align="center" wrap>
                      <Text role="heading" onPress={() => go(s().envId, s().at)} testTag={`story:${s().key}`}>
                        {atOrOn(s().text, s().at)}
                      </Text>
                      <Timestamp
                        at={s().at}
                        style={hourOf(s().at)}
                        role="heading"
                        tone={s().ongoing ? 'danger' : 'default'}
                      />
                    </Row>
                  )}
                </Each>
              </Column>
            </Show>
            <Row justify="spaceBetween" align="center">
              <MomentLine at={at()} every={frame()?.every ?? 900_000} onNow={() => setAt(null)} />
            </Row>
            <Each of={envs()} id={(e) => e.id} first={0} step={2}>
              {(e) => {
                const day = createMemo(() => world.bars(e()))
                const bars = createMemo(() => lastHours(day(), hours()))
                return (
                  <Lane
                    env={e()}
                    bars={bars()}
                    hue={hue()(e().projectId)}
                    state={world.state(e())}
                    brief={briefly(e(), world.state(e()), world)}
                    height={heightOf(sum(bars().requests), most())}
                    at={at()}
                    chosen={picked()?.id === e().id}
                    onMoment={(moment) => {
                      setChosen(e().id)
                      setAt(moment)
                    }}
                    onOpen={() => openEnv(e(), at())}
                  />
                )
              }}
            </Each>
            <Show when={frame()}>{(f) => <Axis testTag="axis" span={f()} at={at()} every={f().every} />}</Show>
          </Column>
        </Scroll>
      </Gate>
    </Page>
  )
}

export function Lane(props: {
  env: Env
  bars: Bars
  hue: Hue
  state: State
  brief: string
  height: number
  at: number | null
  chosen: boolean
  onMoment: (at: number) => void
  onOpen: () => void
}) {
  const counted = () => isCounted(props.bars)
  /** What its end says: of the whole time shown, or of the moment chosen. */
  const told = () => {
    const i = props.at === null ? null : indexAt(props.bars, props.at)
    return i === null ? props.bars : slice(props.bars, startOf(props.bars, i), startOf(props.bars, i + 1))
  }
  const failed = () => failedText(told())
  const Name = () => (
    <>
      <StateMark state={props.state} />
      <Text
        role={props.chosen ? 'strong' : 'body'}
        maxLines={1}
        onPress={props.onOpen}
        testTag={`name:${props.env.id}`}
      >
        {props.env.project}
      </Text>
    </>
  )
  /** Its version, and at the end of the line what it had: in larger text that goes under it, whole. */
  const Rest = (of: { children?: JSX.Element }) => (
    <Row gap={8} align="center" justify="spaceBetween" wrap>
      <Row gap={8} align="center">
        {of.children}
        <EnvTag env={props.env} />
        <Text role="codeSmall" tone="muted" maxLines={1}>
          {props.env.current ? `#${props.env.current.number}` : ''}
        </Text>
      </Row>
      <Text
        role="small"
        tone={
          failed() && !['changed', 'quiet'].includes(props.state) ? 'danger' : counted() ? 'muted' : toneOf(props.state)
        }
        maxLines={2}
      >
        {failed() ??
          (counted()
            ? grouped(sum(told().requests))
            : ['well', 'unread'].includes(props.state)
              ? 'visits not counted'
              : props.brief)}
      </Text>
    </Row>
  )
  return (
    <Column gap={4} testTag={`lane:${props.env.id}`}>
      <Show
        when={isLong(props.env)}
        fallback={
          <Rest>
            <Name />
          </Rest>
        }
      >
        <Row gap={8} align="center">
          <Name />
        </Row>
        <Rest />
      </Show>
      <Show when={counted()}>
        <DayBars
          testTag={`bars:${props.env.id}`}
          bars={props.bars}
          hue={props.hue}
          height={props.height}
          at={props.at}
          onMoment={props.onMoment}
          label={`${props.env.project} ${props.env.name}`}
        />
      </Show>
    </Column>
  )
}

/** The environment chosen, at the moment chosen: one line under everybody's day. */
function Then(props: { env: Env; said: string; at: number | null; served: Deployment | null; onOpen: () => void }) {
  return (
    <Row gap={10} align="center" padding={[12, 16]} testTag="then">
      <Column weight={1} gap={2}>
        <Row gap={6} align="center" wrap>
          <Text role="strong" maxLines={1} onPress={props.onOpen} testTag="then-open">
            {props.env.project}
          </Text>
          <EnvTag env={props.env} />
        </Row>
        <Small maxLines={4} testTag="then-said">
          {props.said}
        </Small>
      </Column>
      <Show when={props.served}>
        {(d) => <Badge text={`#${d().number} ${props.at === null ? 'serves' : 'served'}`} />}
      </Show>
    </Row>
  )
}
