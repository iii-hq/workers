/** An environment at one moment: its day, what was true then, the change before it and what the log said. */

import {
  type Accessor,
  Badge,
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  For,
  type Hue,
  Icon,
  iii,
  Row,
  Show,
  Spacer,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { isBusy, type Problem, start, startKey } from '../actions'
import { openLog } from '../doors'
import { isBack, proofOf, sentenceOf } from '../model/agents'
import type { Act, Bars, Deployment, Env, Group, Usage, Vitals } from '../model/api'
import { beganAt, isCounted, isUp, lastHours, liveOf, looseBy, type State, startOf, sum } from '../model/day'
import { memoryHeard, problemsHeard } from '../model/heard'
import { shutText, usualText } from '../model/logs'
import type { Tally } from '../model/logs-lines'
import {
  around,
  foldLines,
  fullest,
  type Happened,
  happenedIn,
  killedAt,
  type Moment,
  memoryOf,
  momentAt,
  restartsIn,
  tellingFirst,
} from '../model/moment'
import { cameText, partOf, pastOf, troubleOf, untilText } from '../model/needs'
import { barsOver } from '../model/over'
import { changeBefore, isGoing, marksIn, sameText, servedAt, wayBack, wentIn } from '../model/versions'
import {
  bytes,
  grouped,
  HOUR,
  LEVEL,
  lasting,
  MINUTE,
  many,
  needsOf,
  percent,
  short,
  titleOf,
  why,
} from '../model/words'
import {
  activityAsk,
  answerOf,
  deploymentsAsk,
  FN,
  groupsAsk,
  type Kept,
  type LogThen,
  logAsk,
  problemsAsk,
  trafficAsk,
  usageAsk,
  useRead,
  useStream,
  vitalsAsk,
  type World,
} from '../store'
import { StageMark } from './agent'
import { along } from './along'
import { AtMoment, Axis, Clocked, DayBars, Marks, type Span } from './clock'
import { agentAt, HandButton, openAgent } from './hand'
import { Held } from './held'
import { Boxes } from './ink'
import { BackButton, backLine, PutAway } from './need'
import {
  Deed,
  Deeds,
  Figure,
  Heading,
  HoldButton,
  How,
  room,
  Small,
  StateMark,
  share,
  TONE,
  Unhidden,
  Until,
} from './parts'
import { Release } from './release'
import { openDeploy } from './version'

/** Everything a page of an environment reads, and the moment it stands at. */
export interface Place {
  env: Accessor<Env>
  hue: Accessor<Hue>
  world: World
  hours: Accessor<number>
  setHours: (hours: number) => void
  /** The moment it stands at: the one chosen, else when the trouble began; null: now. */
  at: Accessor<number | null>
  setAt: (at: number | null) => void
  /** The hours it shows, and all that is known of its day. */
  bars: Accessor<Bars>
  day: Accessor<Bars>
  span: Accessor<Span>
  state: Accessor<State>
  since: Accessor<number | null>
  moment: Accessor<Moment>
  deployments: Accessor<Kept<readonly Deployment[]>>
  vitals: Accessor<Kept<Vitals>>
  usage: Accessor<Kept<Usage>>
  groups: Accessor<Kept<readonly Group[]>>
  problems: Accessor<Kept<Tally>>
  log: Accessor<Kept<LogThen>>
  /** Who did it, by the project's own record: a deployment names nobody. */
  who: (d: Deployment) => string | null
}

export function usePlaceOf(
  world: World,
  env: Accessor<Env>,
  hue: Accessor<Hue>,
  first: { at?: number | null; hours?: number } = {},
  /** Whether the log's problems and every group are drawn: a phone has no room for them. */
  whole: Accessor<boolean> = () => true,
): Place {
  const [hours, setHours] = createSignal(first.hours ?? 3)
  /** What the person chose, `now` too; null: nothing yet. */
  const [chosen, choose] = createSignal<number | 'now' | null>(first.at ?? null)
  const traffic = useRead<Bars>(() => trafficAsk(env()))
  const deployments = useRead<readonly Deployment[]>(() => deploymentsAsk(env()))
  const vitals = useRead<Vitals>(() => vitalsAsk(env()))
  const usage = useRead<Usage>(() => usageAsk(env()))
  const groups = useRead<readonly Group[]>(() => groupsAsk(env()))
  const activity = useRead<readonly Act[]>(() => activityAsk({ teamId: env().teamId, id: env().projectId }))
  useStream(env)
  const day = createMemo(() => world.bars(env(), traffic()))
  const bars = createMemo(() => lastHours(day(), hours()))
  const span = createMemo(() => ({ from: bars().from, to: startOf(bars(), bars().requests.length) }))
  const state = createMemo(() => world.state(env()))
  const since = createMemo(() => beganAt(day(), answerOf(vitals()), env()))
  const at = createMemo((): number | null => {
    const c = chosen()
    if (c === 'now') return null
    if (c !== null) return c
    // What a person asks first about something that fails is how it began: about when, until the restarts say it to the second.
    if (state() === 'changed') return cameIn(env(), bars())
    const s = since() ?? beganAt(day(), null, env())
    return state() === 'failing' && s !== null && s >= span().from && s < span().to ? s : null
  })
  const moment = createMemo(() =>
    momentAt(at() ?? newest(bars()), bars(), deployments().value, usage().value, groups().value),
  )
  const problems = useRead<Tally>(() => (whole() ? problemsAsk(env(), span().from, span().to) : null))
  const log = useRead<LogThen>(() => logAsk(env(), moment().from, moment().to, world.can(FN.said)))
  const people = createMemo(() => {
    const names = new Map<string, string>()
    for (const a of activity().value ?? []) if (a.person) names.set(a.person, a.who)
    return names
  })
  return {
    env,
    hue,
    world,
    hours,
    setHours,
    at,
    setAt: (t) => choose(t ?? 'now'),
    bars,
    day,
    span,
    state,
    since,
    moment,
    deployments,
    vitals,
    usage,
    groups,
    problems,
    log,
    who: (d) => (d.by ? (people().get(d.by) ?? null) : null),
  }
}

/** Now is the newest stretch with something to say: the one being counted is often still empty. */
function newest(b: Bars): number {
  const last = b.requests.length - 1
  const i = b.requests[last] || last < 1 ? last : last - 1
  return startOf(b, Math.max(0, i)) + b.every / 2
}

/** Where one that just changed stands: when it came, or the last that was counted before it. Never now, which nobody knows. */
const cameIn = (e: Env, b: Bars): number => Math.max(b.from, Math.min(liveOf(e) ?? 0, newest(b)))

// ── How it is ───────────────────────────────────────────────────────────────

/** `Failing since 14:10, for 1 h 2 min`, and what fails. */
export function StateLine(props: {
  place: Place
  /** Its own page isn't open: a way to its versions. */
  beside?: boolean
}) {
  const p = () => props.place
  const known = () => ({ bars: p().bars(), vitals: p().vitals().value, deployments: answerOf(p().deployments()) })
  const title = (): string => {
    const env = p().env()
    const latest = env.latest
    switch (p().state()) {
      case 'failing':
        return troubleOf(env, known())
      case 'changed':
      case 'quiet':
        return cameText(env, known())
      case 'waits':
        return `#${latest?.number} waits for your answer`
      case 'going':
        return isGoing(latest) ? `#${latest?.number} is going live` : 'It is starting'
      case 'stopped':
        return env.status === 'deleting'
          ? 'It is being deleted'
          : env.ownerOnly
            ? 'It is stopped. Ask an owner of the team'
            : 'It is stopped'
      case 'part':
        return partOf(known())
      case 'empty':
        return 'Nothing was deployed here yet'
      case 'unread':
        return isUp(env) ? 'It is up. Its requests aren’t counted now' : 'iii cloud doesn’t say how it is'
      case 'back':
        return 'A problem came back'
      default:
        return 'It is well'
    }
  }
  return (
    <Column gap={8} testTag="state">
      <Row gap={8} align="center">
        <Column weight={1}>
          <How env={p().env()} hue={p().hue()} world={p().world} since={p().since()} named={props.beside} />
        </Column>
        <Show when={props.beside}>
          <Button
            testTag="deploys-of"
            kind="ghost"
            small
            trailingIcon="chevron-right"
            onPress={() => void iii.nav.push('env', { id: p().env().id, tab: 'deploys' })}
          >
            Deploys
          </Button>
        </Show>
      </Row>
      <Text role="title" size={room() === 'phone' ? 28 : 26} maxLines={4} testTag="trouble">
        {title()}
      </Text>
      <Show when={p().world.fresh(p().env())}>{(fresh) => <Until of={fresh()} />}</Show>
      <Show when={p().world.can(FN.handoffs) && (p().world.back(p().env()) ?? agentAt(p().world, p().env()))}>
        {(h) => (
          <Row gap={8} align="center">
            <StageMark of={h()} />
            <Text
              role="small"
              weight={1}
              maxLines={2}
              padding={room() === 'desk' ? 0 : [14, 0]}
              testTag="at-it"
              onPress={() => openAgent(h().handoff)}
            >
              {isBack(h())
                ? `${pastOf(h())}. ${proofOf(h(), 0)} See what the agent did`
                : `An agent has it. ${sentenceOf(h(), () => null)}`}
            </Text>
            <Show when={isBack(h())} fallback={<Icon name="chevron-right" size={14} tone="muted" />}>
              <PutAway of={h()} testTag="put-away" />
            </Show>
          </Row>
        )}
      </Show>
    </Column>
  )
}

// ── The day ─────────────────────────────────────────────────────────────────

export function RequestsChart(props: { place: Place; height: number }) {
  const p = () => props.place
  return (
    <Show
      when={isCounted(p().bars())}
      fallback={
        <Small padding={[8, 0]} testTag="uncounted">
          {p().bars().asOf === null ? 'Its requests aren’t counted' : 'No requests in this time'}
        </Small>
      }
    >
      <DayBars
        testTag="requests"
        bars={p().bars()}
        hue={p().hue()}
        height={props.height}
        at={p().at()}
        onMoment={p().setAt}
        label={`The last ${p().hours()} hours`}
      />
    </Show>
  )
}

export const MemoryChart = (props: { place: Place; group: Group; height: number }) => (
  <Show
    when={props.place.usage().value || !props.place.usage().error}
    fallback={
      <Column height={props.height} justify="center">
        <Small>not read</Small>
      </Column>
    }
  >
    <Memory
      usage={props.place.usage().value}
      vitals={props.place.vitals().value}
      span={props.place.span()}
      at={props.place.at()}
      group={props.group}
      height={props.height}
    />
  </Show>
)

/** `Memory of tracker, of 1 GiB`. */
export const memoryTitle = (g: Group): string =>
  `Memory of ${g.workers.length === 1 ? g.workers[0] : g.name}${g.limit ? `, of ${bytes(g.limit)}` : ''}`

/**
 * A group's memory against what its machine has: grey, and red only at the
 * readings it was killed at, with a square over each. A line or an area takes
 * the color of a project only, so it is drawn as bars.
 */
export function Memory(props: {
  usage: Usage | null
  vitals: Vitals | null
  span: Span
  at: number | null
  group: Group
  height: number
}) {
  const points = createMemo(() =>
    props.usage ? memoryOf(props.usage, props.group.name, props.span.from, props.span.to) : [],
  )
  const restarts = createMemo(() => {
    const v = props.vitals
    if (!v) return []
    return restartsIn(
      { ...v, events: v.events.filter((e) => e.group === props.group.name) },
      props.span.from,
      props.span.to,
    )
  })
  const tones = createMemo(() => {
    const killed = killedAt(points(), restarts(), props.span.from, props.usage?.every ?? 1)
    return points().map((_, i) => (killed.has(i) ? 'danger' : 'dim'))
  })
  return (
    <Clocked at={props.at} span={props.span} height={props.height}>
      <Chart
        testTag={`memory:${props.group.name}`}
        a11yLabel={memoryHeard(memoryTitle(props.group), points(), props.group.limit, restarts().length)}
        kind="bar"
        width={-1}
        height={props.height}
        // A bar that is touched says its number: in a measure that is read.
        series={points().map((p) => (p === null ? null : Math.round(p / MIB)))}
        unit="MiB"
        tones={tones()}
        min={0}
        max={props.group.limit ? (props.group.limit / MIB) * 1.08 : null}
        thresholds={props.group.limit ? [{ value: props.group.limit / MIB, tone: 'muted' }] : null}
      />
      <For each={restarts()}>
        {(at) => (
          <AtMoment at={at} span={props.span} wide={KILL}>
            <Boxes color="red" width={KILL} height={KILL} />
          </AtMoment>
        )}
      </For>
    </Clocked>
  )
}
const KILL = 6
const MIB = 1024 * 1024

/** The warnings and the errors of the log, one bar a stretch: red where one was an error. */
export function ProblemsChart(props: { place: Place; height: number }) {
  const p = () => props.place
  const all = createMemo(() => barsOver(p().problems().value, p().span()))
  const most = () => Math.max(1, ...all().parts.flatMap((x) => x.warn.map((n, i) => n + x.error[i])))
  return (
    <Clocked at={p().at()} span={p().span()} height={props.height}>
      <Row width={-1} height={props.height} testTag="problems-row">
        {along([
          <Spacer weight={Math.max(0.0001, all().before)} />,
          ...[0, 1].map((k) => (
            <Show when={all().parts[k]}>
              {(part) => (
                <Chart
                  testTag={k ? undefined : 'problems'}
                  kind="bar"
                  weight={part().wide}
                  height={props.height}
                  series={part().warn.map((n, i) => n + part().error[i])}
                  tones={part().error.map((n) => (n > 0 ? 'danger' : 'warning'))}
                  max={most()}
                  a11yLabel={k ? undefined : problemsHeard(p().problems().value)}
                />
              )}
            </Show>
          )),
          <Spacer weight={Math.max(0.0001, all().after)} />,
        ])}
      </Row>
    </Clocked>
  )
}
/** `5 warnings and errors`; null: none, or not read. */
export function problemsText(p: Place): string | null {
  const h = p.problems().value
  const n = h ? sum(h.warn) + sum(h.error) : 0
  return n ? `${grouped(n)} ${n === 1 ? 'warning or error' : 'warnings and errors'}` : null
}

/** The group worth a chart where there is room for one: the one that restarts, else the fullest. */
export function groupToShow(
  groups: readonly Group[] | null,
  usage: Usage | null,
  vitals: Vitals | null | undefined,
  span: Span,
): Group | null {
  if (!groups?.length || !usage) return null
  const looping = vitals?.workers.find((w) => w.looping)?.group
  return groups.find((g) => g.name === looping) ?? fullest(groups, usage, span.from, span.to)[0]?.group ?? null
}

/** `width`: of the charts under it. */
export function DayMarks(props: { place: Place; width: number }) {
  const p = () => props.place
  const versions = createMemo(() => marksIn(p().deployments().value ?? [], p().span(), p().span().to))
  return (
    <Show when={versions().length}>
      <Marks
        versions={versions()}
        span={p().span()}
        width={props.width}
        serving={p().env().current?.id ?? null}
        onMoment={(at) => p().setAt(Math.max(p().span().from, at))}
      />
    </Show>
  )
}

export const DayAxis = (props: { place: Place }) => (
  <Axis testTag="axis" span={props.place.span()} at={props.place.at()} every={props.place.bars().every} />
)

// ── The moment ──────────────────────────────────────────────────────────────

export function Figures(props: {
  place: Place
  /** Two and two, where a panel is narrow. */
  narrow?: boolean
}) {
  const m = () => props.place.moment()
  const requests = () => (
    <Show when={m().requests !== null}>
      <Show
        when={m().errors}
        fallback={<Figure value={grouped(m().requests ?? 0)} label="requests, none failed" testTag="f-requests" />}
      >
        <Figure
          testTag="f-requests"
          value={grouped(m().errors ?? 0)}
          tone="danger"
          label={`failed of ${grouped(m().requests ?? 0)}`}
        />
      </Show>
    </Show>
  )
  const memory = () => (
    <Show when={m().memory}>
      {(mem) => (
        <Figure
          testTag="f-memory"
          value={mem().share}
          tone={mem().full ? 'danger' : undefined}
          label={`of ${bytes(mem().limit)}, ${mem().group}`}
        />
      )}
    </Show>
  )
  const quick = () => (
    <Show when={m().quick}>
      {(q) => (
        <Figure
          testTag="f-quick"
          value={q()}
          label="within 0.3 s"
          onPress={() => void iii.nav.push('speed', { id: props.place.env().id, at: props.place.at() ?? 0 })}
        />
      )}
    </Show>
  )
  const serving = () => (
    <Show when={m().serving}>
      {(d) => (
        <Figure
          testTag="f-serving"
          value={`#${d().number}`}
          label={(m().served ?? 0) < MINUTE ? 'serving' : `for ${short(m().served as number)}`}
        />
      )}
    </Show>
  )
  return (
    <Show
      when={props.narrow}
      fallback={
        <Row gap={16} align="start" testTag="figures">
          {requests()}
          {memory()}
          {quick()}
          {serving()}
        </Row>
      }
    >
      <Column gap={16} testTag="figures">
        <Row gap={16} align="start">
          {requests()}
          {memory()}
        </Row>
        <Row gap={16} align="start">
          {quick()}
          {serving()}
        </Row>
      </Column>
    </Show>
  )
}

/** What a version that waits asks for, under the sentence that says so. */
export const Waits = (props: { place: Place; small?: boolean }) => (
  <Show when={props.place.state() === 'waits' && props.place.env().latest}>
    {(d) => (
      <Column gap={10} testTag="waits">
        <Text tone="secondary" maxLines={3}>
          {`#${d().number} ${needsOf(d())}.${props.place.env().current ? ` #${props.place.env().current?.number} serves until then.` : ''}`}
        </Text>
        <Held env={props.place.env()} deployment={d()} world={props.place.world} small={props.small} />
      </Column>
    )}
  </Show>
)

/** Words with times of day in them, which only the app can write. */
const Times = (props: { of: readonly (string | number | null | undefined)[] }) => (
  <Row gap={4} align="center" wrap>
    <For each={props.of}>
      {(x) =>
        typeof x === 'string' ? <Text role="strong">{x}</Text> : <Timestamp at={x} style="time" role="strong" />
      }
    </For>
  </Row>
)
/** The version that changed before the trouble, or the one that serves at the moment. */
export function ChangeCard(props: { place: Place }) {
  interface Change {
    d: Deployment
    text?: string
    /** All that went live in the time in which it began. */
    them?: readonly Deployment[]
    since?: number
    loose?: number
  }
  const p = () => props.place
  const change = createMemo((): Change | null => {
    const all = p().deployments().value
    // How long before it began is said once it is known to the second.
    if (!all || (p().state() === 'failing' && answerOf(p().vitals()) === undefined)) return null
    const since = p().since()
    const at = p().at()
    if (p().state() === 'failing' && since !== null && (at === null || at === since)) {
      const loose = looseBy(p().day(), since)
      const them = wentIn(all, since, loose)
      if (them.length) return { d: them[them.length - 1], them, since, loose }
      const d = changeBefore(all, since, 24 * HOUR)
      if (d) return { d, text: `went live ${lasting(since - (d.finishedAt as number))} before it began` }
    }
    const d = servedAt(all, p().moment().to - 1)
    if (!d) return null
    const ago = (at ?? p().moment().to) - (d.finishedAt as number)
    return { d, text: ago >= MINUTE ? `went live ${lasting(ago)} before` : 'went live then' }
  })
  const what = (c: Change) => (c.them ? sameText(c.them, c.loose ?? 0) : `#${c.d.number} ${c.text}.`)
  const about = (d: Deployment) => [titleOf(d, p().deployments().value ?? []), p().who(d)].filter((x) => x).join(' · ')
  return (
    <Show when={change()}>
      {(c) => (
        <Card testTag="change">
          <Row gap={12} align="center" a11yLabel={`${what(c())} ${about(c().d)}`}>
            <Release state={c().d.current ? 'live' : 'past'} size="large" label={null} />
            <Column weight={1} gap={2}>
              <Show
                when={c().them}
                fallback={
                  <Text role="strong" maxLines={2}>
                    {`#${c().d.number} ${c().text}`}
                  </Text>
                }
              >
                {(them) => (
                  <>
                    <Times of={['It began between', c().since, 'and', (c().since ?? 0) + (c().loose ?? 0)]} />
                    <For each={them()}>{(d) => <Times of={[`#${d.number} went live at`, d.finishedAt]} />}</For>
                  </>
                )}
              </Show>
              <Text role="small" tone="secondary" maxLines={2}>
                {about(c().d)}
              </Text>
            </Column>
            <Timestamp at={c().d.finishedAt} style="short" role="small" tone="muted" />
          </Row>
        </Card>
      )}
    </Show>
  )
}

/** What the log said in the moment: each sentence once, problems first. */
export function LogCard(props: { place: Place; most: number }) {
  const p = () => props.place
  const rows = createMemo(() => {
    const log = p().log().value
    if (!log) return null
    // The ones that tell the most are picked, and read as a log is: the newest on top.
    const picked =
      log.kind === 'said'
        ? tellingFirst(log.page.sentences, props.most).map((s) => ({
            ...s,
            text: usualText(s),
            worker: s.who,
            at: s.last,
            isNew: s.state === 'new',
          }))
        : foldLines(log.lines, props.most).map((l) => ({ ...l, id: `${l.at} ${l.text}`, isNew: false }))
    return picked.sort((a, b) => (b.at ?? 0) - (a.at ?? 0))
  })
  const capped = () => {
    const log = p().log().value
    return log?.kind === 'said' && !!log.page.capped
  }
  const unhidden = () => {
    const log = p().log().value
    return log?.kind === 'said' ? shutText(log.page.unhidden) : null
  }
  return (
    <Column gap={6} testTag="log">
      <Row gap={8} align="center" justify="spaceBetween">
        <Column weight={1}>
          <Heading title="THE LOG THEN" aside={capped() ? 'the newest lines only' : undefined} />
        </Column>
        <Show when={openLog}>
          {(open) => (
            <Button
              testTag="open-log"
              kind="ghost"
              small
              trailingIcon="chevron-right"
              onPress={() => open()(p().env(), { from: p().moment().from, to: p().moment().to })}
            >
              Open the log
            </Button>
          )}
        </Show>
      </Row>
      <Show
        when={rows()}
        fallback={
          <Show when={p().log().error} fallback={<Spinner padding={8} />}>
            {(e) => <Small testTag="log-error">{`Couldn’t read the log: ${why(e())}`}</Small>}
          </Show>
        }
      >
        {(all) => (
          <Show
            when={all().length}
            fallback={
              <Small testTag="log-empty">
                {capped() ? 'Not all of it could be read, and nothing was found' : 'It said nothing in this time'}
              </Small>
            }
          >
            <Unhidden text={unhidden()} />
            <For each={all()}>
              {(l) => (
                <Row gap={8} align="start">
                  <Timestamp at={l.at} style="time" role="codeSmall" tone="faint" />
                  <Column weight={1} gap={2}>
                    <Text role="codeSmall" maxLines={3} selectable>
                      {l.text}
                    </Text>
                    <Row gap={6} align="center">
                      <Text role="small" tone={TONE[l.level]} maxLines={1}>
                        {[l.worker, LEVEL[l.level], l.count > 1 ? `${grouped(l.count)} times` : null]
                          .filter((x) => x)
                          .join(' · ')}
                      </Text>
                      <Show when={l.isNew}>
                        <Badge text="new" variant="warn" />
                      </Show>
                    </Row>
                  </Column>
                </Row>
              )}
            </For>
          </Show>
        )}
      </Show>
    </Column>
  )
}

/** Each worker, whether it is ready and how often it restarted. */
export function WorkersNow(props: { place: Place }) {
  const v = () => props.place.vitals()
  return (
    <Column gap={6} testTag="workers">
      <Heading title="WORKERS NOW" />
      <Show
        when={v().value}
        fallback={<Small>{v().error ? `Couldn’t read them: ${why(v().error)}` : 'Reading…'}</Small>}
      >
        {(vitals) => (
          <For each={vitals().workers}>
            {(w) => (
              <Row gap={8} align="center">
                <StateMark state={w.looping ? 'failing' : w.ready ? 'well' : 'part'} size={14} />
                <Text weight={1} maxLines={1}>
                  {w.worker}
                </Text>
                <Text role="small" tone={w.looping ? 'danger' : 'muted'} maxLines={1}>
                  {w.looping
                    ? `restarted ${grouped(w.restarts)} times`
                    : w.ready
                      ? w.restarts
                        ? `ready, ${grouped(w.restarts)} restarts`
                        : 'ready'
                      : 'not ready'}
                </Text>
              </Row>
            )}
          </For>
        )}
      </Show>
    </Column>
  )
}

/** What the person looks at, for an agent. */
export function problemOf(p: Place): Problem {
  const m = p.moment()
  const [failing, fresh] = [p.state() === 'failing', p.state() === 'changed']
  // What just changed is handed over with what failed until then.
  const since = fresh ? beganAt(p.day(), p.vitals().value, p.env(), true) : p.since()
  const known = { bars: p.bars(), vitals: p.vitals().value }
  // From where it began to now: all of the trouble, and not only its first minutes.
  const whole =
    (failing || fresh) && since !== null && [null, fresh ? cameIn(p.env(), p.bars()) : since].includes(p.at())
  return {
    from: whole ? (since as number) : m.from,
    to: whole ? Date.now() : Math.min(m.to, Date.now()),
    says: failing ? troubleOf(p.env(), known) : (fresh && untilText(p.env(), known)) || 'Something happened here',
    deployment: (m.serving ?? p.env().current)?.id ?? null,
    worker: p.env().health?.looping[0] ?? null,
  }
}

/** What an agent gets with the moment, counted as the screen counts it. */
export function getsOf(p: Place): string[] {
  const problem = problemOf(p)
  const [from, to] = [problem.from, problem.to]
  const v = p.vitals().value
  const restarts = v ? restartsIn(v, from, to).length : 0
  const failed = p.bars().errors.reduce((a, n, i) => a + (startOf(p.bars(), i) >= from ? n : 0), 0)
  const log = p.log().value
  const fresh = log?.kind === 'said' ? log.page.sentences.filter((g) => g.state === 'new').length : 0
  return [
    ...(restarts ? [many(restarts, 'restart')] : []),
    ...(failed ? [`${many(failed, 'request')} that failed`] : []),
    ...(fresh ? [`${many(fresh, 'new thing')} in the log`] : []),
    ...(problem.deployment ? [`what #${(p.moment().serving ?? p.env().current)?.number} changed`] : []),
  ]
}

/**
 * To go back once more is nothing to offer of one that just came, whatever waits or is on its way: its versions have the
 * way, and what an agent saw come back is known.
 */
const offersBack = (p: Place): boolean => p.state() === 'back' || p.world.serves(p.env()) !== 'changed'

/** Hands it to an agent, or takes the version back; what each does is a line under them. */
export function Steps(props: { place: Place; small?: boolean }) {
  const p = () => props.place
  const env = () => p().env()
  const back = () => env().status === 'active' && offersBack(p())
  const canStart = () => p().world.can(FN.write) && env().status === 'stopped' && !env().ownerOnly
  const line = () =>
    p().world.can(FN.write) && wayBack(p().deployments().value ?? []) && back()
      ? backLine(p().world, env(), p().deployments().value)
      : canStart() && env().production
        ? 'Press and hold.'
        : null
  return (
    <Column gap={6} testTag="steps">
      <Deeds>
        <Show when={news(env())}>
          {(d) => (
            <Deed>
              <Button
                testTag="see-version"
                kind="outline"
                small={props.small}
                weight={share()}
                onPress={() => openDeploy(env(), d().id)}
              >
                {d().status === 'failed' ? `See why #${d().number} failed` : `See #${d().number} go live`}
              </Button>
            </Deed>
          )}
        </Show>
        <Show when={env().current}>
          <HandButton
            env={env()}
            world={p().world}
            problem={() => problemOf(p())}
            gets={() => getsOf(p())}
            small={props.small}
            fill
          />
        </Show>
        <Show when={back()}>
          <BackButton env={env()} world={p().world} deployments={p().deployments().value} small={props.small} fill />
        </Show>
        <Show when={canStart()}>
          <Deed>
            <Show
              when={env().production}
              fallback={
                <Button
                  testTag="start"
                  kind="primary"
                  weight={share()}
                  small={props.small}
                  loading={isBusy(startKey(env()))}
                  onPress={() => void start(env())}
                >
                  Start it
                </Button>
              }
            >
              <HoldButton
                production
                testTag="start"
                weight={share()}
                small={props.small}
                loading={isBusy(startKey(env()))}
                what={[env()]}
                send={start}
              >
                Start it
              </HoldButton>
            </Show>
          </Deed>
        </Show>
      </Deeds>
      <Show when={line()}>
        {(l) => (
          <Small align="center" maxLines={3} testTag="back-line">
            {l()}
          </Small>
        )}
      </Show>
    </Column>
  )
}

/** The newest version, when it is on its way or never got there. */
const news = (e: Env): Deployment | null =>
  e.status === 'active' && (isGoing(e.latest) || e.latest?.status === 'failed') ? e.latest : null

/** Whether there is anything a person can do here. */
export const hasSteps = (p: Place): boolean =>
  !!news(p.env()) ||
  (p.world.canHand() && !!p.env().current) ||
  (p.world.can(FN.write) &&
    (p.env().status === 'active'
      ? offersBack(p) && !!wayBack(p.deployments().value ?? [])
      : p.env().status === 'stopped' && !p.env().ownerOnly))

/** The whole of the moment's day, in words, for a wide page's rows. */
export const dayTotals = (b: Bars): string => {
  const [requests, errors] = [sum(b.requests), sum(b.errors)]
  return errors ? `${grouped(requests)}, ${grouped(errors)} failed` : grouped(requests)
}
export const quickShare = (b: Bars): (number | null)[] =>
  b.requests.map((_, i) => (b.timed?.[i] ? Math.round((100 * (b.quick?.[i] ?? 0)) / b.timed[i]) : null))
export const quickTotal = (b: Bars): string | null => {
  const timed = sum(b.timed)
  return timed ? percent(sum(b.quick), timed) : null
}

/** What happened before the moment and after it: a tap walks there. */
export function Walk(props: { place: Place }) {
  const p = () => props.place
  const steps = createMemo(() => {
    const all = happenedIn(p().deployments().value ?? [], p().vitals().value, p().span().from, p().span().to)
    return around(all, p().at() ?? Number.POSITIVE_INFINITY)
  })
  const Step = (step: { what: Happened | null; way: 'before' | 'after' }) => (
    <Column weight={1} gap={2} align={step.way === 'before' ? 'start' : 'end'}>
      <Show when={step.what}>
        {(h) => (
          <>
            <Row gap={4} align="center">
              <Small>{step.way === 'before' ? 'Before,' : 'After,'}</Small>
              <Timestamp at={h().at} style="time" role="codeSmall" tone="muted" />
            </Row>
            <Button
              testTag={`to-${step.way}`}
              kind="ghost"
              small
              icon={step.way === 'before' ? 'chevron-left' : undefined}
              trailingIcon={step.way === 'after' ? 'chevron-right' : undefined}
              onPress={() => p().setAt(h().at)}
            >
              {h().text}
            </Button>
          </>
        )}
      </Show>
    </Column>
  )
  return (
    <Row gap={12} align="center" testTag="walk" visible={!!steps().before || !!steps().after}>
      <Step what={steps().before} way="before" />
      <Step what={steps().after} way="after" />
    </Row>
  )
}
