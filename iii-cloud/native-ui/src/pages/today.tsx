/** The first page on a desk: a row for each environment, its day, and what it asks for at its end. */

import {
  type Accessor,
  Button,
  Card,
  Column,
  createMemo,
  Divider,
  type Hue,
  iii,
  Row,
  Scroll,
  Segmented,
  Show,
  Text,
  Timeline,
  Timestamp,
} from '@iii-dev/native-ui'
import { isBusy, start, startKey } from '../actions'
import type { Act, Deployment, Env, Group as Machines, Usage } from '../model/api'
import { isCounted, lastHours, type State, startOf, sum, WORD } from '../model/day'
import { failedText, isBroken, isUrgent, type Need, needsOfAll } from '../model/needs'
import { reuse } from '../model/same'
import { lineOf } from '../model/thread'
import type { Crossing } from '../model/up'
import { inOrder, isGoing, marksIn } from '../model/versions'
import { doing, grouped, titleOf } from '../model/words'
import { activityAsk, groupsAsk, headOf, usageAsk, useCanWrite, useRead, useReads, type World } from '../store'
import { LooseCards, WereLoose } from '../ui/agent'
import { Axis, DayBars, Marks } from '../ui/clock'
import { briefly } from '../ui/envrow'
import { useKept } from '../ui/kept'
import { groupToShow, Memory, memoryTitle } from '../ui/moment'
import { NeedActions, NeedDetail, NeedTitle, openEnv } from '../ui/need'
import { about, Each, EnvName, EnvTag, Heading, HoldButton, isLong, Small, toneOf } from '../ui/parts'
import { ReleaseTag, Stages } from '../ui/release'
import { openDeploy } from '../ui/version'
import { worstFirst } from './day'

const ORDERS = ['Needs first', 'By project', 'By environment'] as const
const HOURS = [3, 6, 12, 24] as const

interface Group {
  key: string
  title: string | null
  envs: readonly Env[]
}

export function Today(props: {
  world: World
  hue: (projectId: string) => Hue
  waiting: (projectId: string) => Crossing | null
}) {
  const w = () => props.world
  const [order, setOrder] = useKept('today order', 0)
  const [hours, setHours] = useKept<number>('today hours', 6)
  const [at, setAt] = useKept<number | null>('today at', null)
  const needs = createMemo<readonly Need[]>(
    (old) => reuse(old, needsOfAll(w().projects(), w().agents(), w().known, w().back)),
    [],
  )
  const head = createMemo(() => headOf(w(), needs()))
  const needOf = (e: Env) => needs().find((n) => n.env.id === e.id) ?? null
  const grouped = (): Group[] => {
    if (order() === 1)
      return w()
        .projects()
        .map((p) => ({ key: p.id, title: p.name, envs: inOrder(p.envs) }))
    if (order() === 2) {
      const names = [...new Set(inOrder(w().envs()).map((e) => e.name))]
      return names.map((name) => ({
        key: name,
        title: name,
        envs: worstFirst(
          w()
            .envs()
            .filter((e) => e.name === name),
          w(),
        ),
      }))
    }
    const wanted = (e: Env) => {
      const i = needs().findIndex((n) => n.env.id === e.id)
      return i < 0 ? needs().length : i
    }
    return [{ key: 'all', title: null, envs: [...worstFirst(w().envs(), w())].sort((a, b) => wanted(a) - wanted(b)) }]
  }
  // The same lines in the same order are the same list: a new one goes through every line there is.
  const groups = createMemo<Group[]>((old) => reuse(old, grouped()), [])
  const barsOf = (e: Env) => lastHours(w().bars(e), hours())
  const frame = createMemo(() => {
    const one = w()
      .envs()
      .find((e) => isCounted(barsOf(e)))
    const first = one && barsOf(one)
    return first ? { from: first.from, to: startOf(first, first.requests.length), every: first.every } : null
  })
  return (
    <Scroll weight={1} testTag="today">
      <Column gap={12} padding={[24, 28, 32, 28]}>
        <Row gap={16} align="end">
          <Column weight={1} gap={4} testTag="headline">
            <Text role="display" maxLines={1}>
              {head().title}
            </Text>
            <Text role="large" tone="secondary" maxLines={2}>
              {head().detail}
            </Text>
          </Column>
          <Segmented
            testTag="order"
            compact
            options={[...ORDERS]}
            selected={order()}
            onSelect={(i: number) => setOrder(i)}
          />
          <Segmented
            testTag="hours"
            compact
            options={HOURS.map((h) => `${h} h`)}
            selected={HOURS.indexOf(hours() as (typeof HOURS)[number])}
            onSelect={(i: number) => setHours(HOURS[i] ?? 24)}
          />
        </Row>
        <Show when={w().free().length}>
          <Row gap={8} wrap>
            <LooseCards world={w()} hue={props.hue} />
            <WereLoose world={w()} hue={props.hue} />
          </Row>
        </Show>
        <Each of={groups()} id={(g) => g.key} first={4} step={1}>
          {(g) => (
            <Column gap={10} testTag={`group:${g().key}`}>
              <Show when={g().title}>{(t) => <Heading title={t().toUpperCase()} />}</Show>
              <Each of={g().envs} id={(e) => e.id} first={0} step={1}>
                {(e) => (
                  <>
                    <Divider />
                    <EnvLine
                      env={e()}
                      world={w()}
                      hue={props.hue(e().projectId)}
                      state={w().state(e())}
                      need={needOf(e())}
                      waiting={props.waiting(e().projectId)}
                      hours={hours()}
                      at={at()}
                      onMoment={setAt}
                    />
                  </>
                )}
              </Each>
            </Column>
          )}
        </Each>
        <Show when={frame()}>
          {(f) => (
            <Row gap={20}>
              <Column width={NAME} />
              <Column weight={1}>
                <Axis testTag="axis" span={f()} at={at()} every={f().every} />
              </Column>
              <Column width={COUNT + ACTION + 20} />
            </Row>
          )}
        </Show>
        <Show when={frame()}>{(f) => <Changes world={w()} span={f} />}</Show>
      </Column>
    </Scroll>
  )
}

const NAME = 210
const COUNT = 132
const ACTION = 316

function EnvLine(props: {
  env: Env
  world: World
  hue: Hue
  state: State
  need: Need | null
  waiting: Crossing | null
  hours: number
  at: number | null
  onMoment: (at: number) => void
}) {
  const day = createMemo(() => props.world.bars(props.env))
  const bars = createMemo(() => lastHours(day(), props.hours))
  /** What is drawn of one that fails stays until there is a word of what came. */
  const loud = () => props.state === 'failing' || props.state === 'changed'
  const going = () => (isGoing(props.env.latest) ? props.env.latest : null)
  const failed = () => failedText(bars())
  const current = () => props.env.current
  const span = () => ({ from: bars().from, to: startOf(bars(), bars().requests.length) })
  /** Its versions of these hours, from the summary where its list wasn't read. */
  const marks = createMemo(() => {
    const listed = props.world.known(props.env.id).deployments
    const all = listed ?? [props.env.latest, props.env.current].filter((d): d is Deployment => d !== null)
    return marksIn(all, span(), span().to)
  })
  // Where a worker restarts, its memory says the most: read for these rows only.
  const vitals = () => props.world.known(props.env.id).vitals ?? null
  const restarts = createMemo(
    () =>
      loud() &&
      !!(props.state === 'failing'
        ? vitals()?.workers.some((w) => w.looping)
        : vitals()?.events.some((e) => e.type !== 'scale' && e.at >= span().from)),
  )
  const usage = useRead<Usage>(() => (restarts() ? usageAsk(props.env) : null))
  const machines = useRead<readonly Machines[]>(() => (restarts() ? groupsAsk(props.env) : null))
  const full = createMemo(() => (restarts() ? groupToShow(machines().value, usage().value, vitals(), span()) : null))
  return (
    <Row gap={20} align="center" padding={[4, 0]} testTag={`line:${props.env.id}`}>
      <Column width={NAME} gap={4}>
        <Row>
          <EnvName env={props.env} hue={props.hue} state={props.state} strong />
        </Row>
        <Show when={isLong(props.env)}>
          <Row>
            <EnvTag env={props.env} />
          </Row>
        </Show>
        <Text
          role="small"
          tone={toneOf(props.state)}
          maxLines={2}
          testTag={`open:${props.env.id}`}
          onPress={() => openEnv(props.env, props.at)}
        >
          {props.need ? WORD[props.state] : briefly(props.env, props.state, props.world)}
        </Text>
      </Column>
      <Column weight={1}>
        <Show
          when={isCounted(bars())}
          fallback={
            <Text role="small" tone="faint">
              {props.env.status === 'stopped' ? 'It is off' : !current() ? '' : 'Visits not counted'}
            </Text>
          }
        >
          <Column gap={2}>
            <Show when={marks().length}>
              <Marks
                versions={marks()}
                span={span()}
                width={about(NAME + COUNT + ACTION + 60 + 56)}
                serving={current()?.id ?? null}
              />
            </Show>
            <DayBars
              testTag={`bars:${props.env.id}`}
              bars={bars()}
              hue={props.hue}
              height={loud() ? 72 : 40}
              at={props.at}
              onMoment={props.onMoment}
              label={`${props.env.project} ${props.env.name}`}
            />
            <Show when={full()}>
              {(g) => (
                <Column gap={2} padding={[6, 0, 0, 0]} testTag={`memory-of:${props.env.id}`}>
                  <Small maxLines={1}>{memoryTitle(g())}</Small>
                  <Memory usage={usage().value} vitals={vitals()} span={span()} at={props.at} group={g()} height={36} />
                </Column>
              )}
            </Show>
          </Column>
        </Show>
      </Column>
      <Column width={COUNT} gap={2}>
        <Show when={current()}>{(d) => <ReleaseTag number={d().number} state="live" />}</Show>
        <Text
          role="small"
          tone={failed() && !['changed', 'quiet'].includes(props.state) ? 'danger' : 'muted'}
          maxLines={2}
        >
          {failed() ?? (isCounted(bars()) ? `${grouped(sum(bars().requests))} requests` : '')}
        </Text>
      </Column>
      <Column width={ACTION} testTag={`does:${props.env.id}`}>
        <Show
          when={props.need}
          fallback={
            <Show when={going()} fallback={<Calm env={props.env} state={props.state} />}>
              {(g) => (
                <Column gap={6}>
                  <Row gap={8} align="center">
                    <Text
                      role="smallStrong"
                      weight={1}
                      maxLines={1}
                      testTag={`going:${g().id}`}
                      onPress={() => openDeploy(props.env, g().id)}
                    >
                      {`#${g().number} is ${doing(g())}`}
                    </Text>
                    <Timestamp at={g().startedAt ?? g().createdAt} style="elapsed" role="codeSmall" tone="muted" />
                  </Row>
                  <Stages
                    done={g().stages.filter((s) => s.status === 'passed' || s.status === 'skipped').length}
                    of={g().stages.length}
                    label={doing(g())}
                  />
                </Column>
              )}
            </Show>
          }
        >
          {(n) => (
            <Card tone={isBroken(n()) ? 'danger' : isUrgent(n()) ? 'attention' : 'default'} gap={8} testTag={n().key}>
              <NeedTitle need={n()} waiting={n().ready ? props.waiting : null} small />
              <NeedDetail need={n()} small />
              <NeedActions need={n()} world={props.world} small />
            </Card>
          )}
        </Show>
      </Column>
    </Row>
  )
}

/** Nothing is asked: the version there, or the way to turn it on. */
function Calm(props: { env: Env; state: State }) {
  const d = () => props.env.current
  const can = useCanWrite()
  const canStart = () => can() && props.env.status === 'stopped' && !props.env.ownerOnly
  return (
    <Show
      when={canStart()}
      fallback={
        <Show when={d()}>
          {(v) => (
            <Row gap={6} align="center">
              <Small maxLines={1} weight={1}>
                {titleOf(v())}
              </Small>
              <Timestamp at={v().finishedAt} style="relative" role="small" tone="faint" />
            </Row>
          )}
        </Show>
      }
    >
      <Row>
        <Show
          when={props.env.production}
          fallback={
            <Button
              testTag={`start:${props.env.id}`}
              small
              kind="outline"
              icon="power"
              loading={isBusy(startKey(props.env))}
              onPress={() => void start(props.env)}
            >
              Start
            </Button>
          }
        >
          <HoldButton
            production
            testTag={`start:${props.env.id}`}
            small
            kind="outline"
            icon="power"
            loading={isBusy(startKey(props.env))}
            what={[props.env]}
            send={start}
          >
            Start
          </HoldButton>
        </Show>
      </Row>
    </Show>
  )
}

/** Who changed something in the same hours: a lane for each person, and the last change in words. */
function Changes(props: { world: World; span: Accessor<{ from: number; to: number; every: number }> }) {
  const logs = useReads<readonly Act[]>(() => props.world.projects().slice(0, 8).map(activityAsk))
  const acts = createMemo(() =>
    [...logs().values()]
      .flatMap((k) => k.value ?? [])
      // What iii cloud does by itself after a click isn't somebody's change.
      .filter((a) => a.at >= props.span().from && a.at <= Date.now() && a.summary && a.by !== 'cloud')
      .sort((a, b) => b.at - a.at),
  )
  const people = createMemo(() => [...new Set(acts().map((a) => a.who))].slice(0, 8))
  const [picked, setPicked] = useKept<string | null>('today picked', null)
  const shown = () => acts().find((a) => a.id === picked()) ?? acts()[0]
  const where = (a: Act) => props.world.env(a.environmentId)
  return (
    <Show when={acts().length}>
      <Column gap={8} padding={[16, 0, 0, 0]} testTag="changes">
        <Heading title="WHO CHANGED SOMETHING" />
        <Row gap={20} align="start">
          <Column weight={1}>
            <Timeline
              testTag="people"
              width={-1}
              from={props.span().from}
              to={props.span().to}
              zone={iii.env.timeZone}
              labelWidth={NAME + 20}
              tracks={people().map((who) => ({
                id: who,
                label: who,
                marks: acts()
                  .filter((a) => a.who === who)
                  .slice(0, 60)
                  .map((a) => ({ at: a.at, id: a.id })),
              }))}
              onSelect={(who: string, mark: string | null) =>
                setPicked(mark ?? acts().find((a) => a.who === who)?.id ?? null)
              }
            />
          </Column>
          <Column width={COUNT + ACTION + 20} gap={2} testTag="change-said">
            <Show when={shown()}>
              {(a) => (
                <>
                  <Row gap={6} align="center">
                    <Text role="smallStrong" maxLines={1}>
                      {a().who}
                    </Text>
                    <Timestamp at={a().at} style="relative" role="small" tone="muted" />
                  </Row>
                  <Text role="small" tone="secondary" maxLines={3}>
                    {[
                      where(a()) ? `${where(a())?.project} ${where(a())?.name}` : null,
                      lineOf(a(), where(a()) ?? undefined),
                    ]
                      .filter((x) => x)
                      .join(': ')}
                  </Text>
                </>
              )}
            </Show>
          </Column>
        </Row>
      </Column>
    </Show>
  )
}
