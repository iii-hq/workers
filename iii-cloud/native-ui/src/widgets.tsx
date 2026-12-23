/**
 * What iii cloud puts on Home. Each tells one thing at a glance and leads to
 * the page where it is answered: a widget changes nothing, for a finger that
 * only wanted to turn a page is not a yes to production.
 *
 * They read what the pages read, once for all of them, but without hurry
 * (`Calmly`): the projects every minute, anything else every five, and
 * nothing while Home isn't seen. No stream is opened for them.
 */

import {
  type Accessor,
  Box,
  Button,
  Chart,
  Column,
  createEffect,
  createMemo,
  createSignal,
  defineWidget,
  iii,
  type JSX,
  type JsonObject,
  param,
  Row,
  Show,
  Spacer,
  Spinner,
  Text,
  Timestamp,
  type Tone,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { type Bars, type Deployment, type Env, str, type Usage, type Vitals } from './model/api'
import { isCounted } from './model/day'
import { drawnText, nothingWrong } from './model/logs'
import { saidAsk, type Told } from './model/logs-read'
import { firstOf, fullIn, fullness, type Machines, usedOf, whoIn } from './model/machines'
import { endOf } from './model/moment'
import { type Head, type Need, needsOfAll } from './model/needs'
import type { Rect } from './model/png'
import { iOf } from './model/release'
import { hourOf, quickOf, speedOf } from './model/speed'
import { readLate, type Store } from './model/stores'
import { isGoing, wayBack } from './model/versions'
import { joined, laid, newestOf, type Sent, sentOf, tallOf, WEEK, type WeekTold, weekOf } from './model/week'
import {
  aboutOf,
  dayText,
  detailLines,
  doorOf,
  fitting,
  grownOf,
  isLow,
  lanesIn,
  marksOf,
  queueBars,
  readSeen,
  type Seen,
  seenNow,
  vesselOf,
} from './model/widgets'
import { and, bytes, called, DAY, doing, grouped, HOUR, lasting, MINUTE, short, TOO_OLD, titleOf } from './model/words'
import { worstFirst } from './pages/day'
import {
  Calmly,
  deploymentsAsk,
  FN,
  headOf,
  type Kept,
  now,
  trafficAsk,
  unseenIn,
  usageAsk,
  useClock,
  useRead,
  useReads,
  useWorld,
  vitalsAsk,
  type World,
} from './store'
import { along } from './ui/along'
import { Axis, DayBars, Marks } from './ui/clock'
import { briefly } from './ui/envrow'
import { machinesAsk, storesAsk } from './ui/house'
import { Boxes, type InkColor } from './ui/ink'
import { Each, huesOf, StateMark, toneOf } from './ui/parts'
import { Release, Stages } from './ui/release'
import { sentAsk } from './week'

// ── What they share ─────────────────────────────────────────────────────────

interface Home {
  world: World
  needs: Accessor<readonly Need[]>
  /** The environment it is about. */
  env: Accessor<Env | null>
  /** Which one was chosen; null: none, and it is told by itself. */
  chosen: Accessor<string | null>
  box: Accessor<{ w: number; h: number }>
  size: Accessor<string>
}
const CHOICE = 'environment'
/** The first option of the form: none was chosen. */
const ANY = 'any'
/** `fits`: the environments it could be about; `first`: the ones it is about rather, where nobody chose. */
function useHome(fits?: (e: Env) => boolean, first?: (e: Env) => boolean): Home {
  const w = useWidget()
  const world = useWorld(() => [], 0)
  const chosen = () => {
    const id = str((w.params() as JsonObject)[CHOICE])
    return id === ANY ? null : id
  }
  const needs = createMemo(() => needsOfAll(world.projects(), world.agents(), world.known))
  return {
    world,
    needs,
    chosen,
    env: createMemo(
      () =>
        (first && !chosen() && aboutOf(null, world.envs(), needs(), first)) ||
        aboutOf(chosen(), world.envs(), needs(), fits),
    ),
    box: w.box,
    size: w.size,
  }
}
const online = (e: Env): boolean => !!e.current && e.status === 'active'

/** The frame: what stands in the way of it, else what it tells, and since when that is so where it can't be read. */
function Frame(props: {
  tag: string
  home: Home
  /** It is about one environment: what it says where there is none. */
  none?: string
  /** What it reads besides the projects. */
  from?: Kept<unknown>
  /** Read, and there is nothing to tell. */
  empty?: string | null
  title?: string
  aside?: string
  badge?: string
  tone?: Tone
  open?: string
  params?: JsonObject
  children: JSX.Element
}) {
  const w = () => props.home.world
  const env = () => (props.none ? props.home.env() : null)
  /** A sentence; empty while it is read; null: nothing. */
  const way = createMemo((): string | null => {
    const look = w().look()
    if (!look.value) return look.error ? 'Couldn’t read iii cloud' : ''
    if (look.value.sign !== 'in' || look.value.key) return 'Sign in to see it here'
    if (!w().ready()) return ''
    if (!w().projects().length) return w().silent().length ? 'Couldn’t read your projects' : 'No project yet'
    if (props.none && !env()) {
      // What can't be seen may be there.
      const unseen = unseenIn(w())
      if (unseen.length) return `${and(unseen, 2)} can’t be read`
      return props.home.chosen() ? 'It isn’t here any more' : props.none
    }
    if (props.from && !props.from.value) return props.from.error ? 'Couldn’t read it now' : ''
    return props.empty ?? null
  })
  const old = () => {
    const [from, look, silent] = [props.from, w().look(), w().silent()[0]]
    if (from?.error) return from.at
    if (silent) return silent.at
    return look.error || !iii.env.online ? (from?.at ?? look.at) : null
  }
  /** In the corner of the head, which has room at every size. */
  const age = () => {
    const at = old()
    return at === null ? null : `${short(Math.max(MINUTE, now() - at))} old`
  }
  useClock(() => old() !== null)
  return (
    <Widget
      testTag={`home-${props.tag}`}
      title={props.title ?? (env()?.production ? env()?.project : env() && called(env() as Env))}
      subtitle={props.none && !env() ? undefined : props.aside}
      badge={way() === null ? (age() ?? props.badge) : undefined}
      tone={way() === null ? props.tone : undefined}
      open={way() === null || way() === props.empty ? props.open : 'root'}
      openParams={way() === null || way() === props.empty ? props.params : undefined}
    >
      <Show
        when={way() === null}
        fallback={
          <Column weight={1} align="center" justify="center">
            <Show when={way()} fallback={<Spinner />}>
              <Text role="small" tone="muted" align="center" maxLines={3} testTag="in-the-way">
                {way() ?? ''}
              </Text>
            </Show>
          </Column>
        }
      >
        <Column weight={1} gap={isLow(props.home.box().h) ? 0 : 4}>
          {props.children}
        </Column>
      </Show>
    </Widget>
  )
}

const Line = (props: { children: string; tone?: Tone; lines?: number; testTag?: string }) => (
  <Text role="small" tone={props.tone ?? 'muted'} maxLines={props.lines ?? 1} testTag={props.testTag}>
    {props.children}
  </Text>
)
/** Keeps what follows it at the foot. */
const Fill = () => <Spacer weight={1} />
const Big = (props: { children: string; size?: number; testTag?: string }) => (
  <Text role="display" size={props.size ?? 40} maxLines={1} testTag={props.testTag}>
    {props.children}
  </Text>
)

// ── What needs you ──────────────────────────────────────────────────────────

const ROW = 44

function NeedsView() {
  const h = useHome()
  const urgent = createMemo(() => h.needs().filter((n) => n.kind !== 'ready'))
  /** One version may lead back: the way is told by the versions of the one that fails, read anyway. */
  const back = (n: Need) => wayBack(h.world.known(n.env.id).deployments ?? [])?.target ?? null
  const [turned, setTurned] = createSignal<string | null>(null)
  /**
   * The one it tells. While Home is seen it stays until it is answered or `Next` is pressed, whatever comes up
   * meanwhile: nothing changes by itself under a finger. Coming back to Home starts at the worst again.
   */
  const first = createMemo((was: Need | null): Need | null => {
    const at = turned() ?? (iii.env.visible ? was?.key : null)
    return h.needs().find((n) => n.key === at) ?? urgent()[0] ?? h.needs()[0] ?? null
  }, null)
  createEffect(() => {
    if (!iii.env.visible) setTurned(null)
  })
  const at = () => urgent().findIndex((n) => n.key === first()?.key)
  const door = createMemo(() => {
    const n = first()
    return n && doorOf(n, back(n))
  })
  const head = createMemo(() => headOf(h.world, h.needs()))
  const fit = () => Math.max(1, Math.floor((h.box().h - 40) / ROW))
  const one = () => h.size() === 'M' && first()
  /** The lines its detail has between the title and the buttons. */
  const room = () => detailLines(first()?.title ?? '', h.box())
  const tone = (): Tone | undefined => {
    const n = first()
    return !one() || !n || n.kind === 'ready' ? undefined : n.kind === 'failing' ? 'danger' : 'attention'
  }
  const Rows = () => (
    <Column gap={6}>
      <Text role="strong" maxLines={1} testTag="needs-title">
        {head().title}
      </Text>
      <Line lines={2}>{head().detail}</Line>
      <Each of={h.needs().slice(0, fit())} id={(n) => n.key}>
        {(n) => (
          <Row gap={10} align="center" height={ROW - 6} testTag={`need:${n().key}`}>
            <StateMark state={h.world.state(n().env)} />
            <Column weight={1}>
              <Text role="smallStrong" maxLines={1}>
                {n().title}
              </Text>
              <Line>{called(n().env)}</Line>
            </Column>
          </Row>
        )}
      </Each>
      <Show when={h.needs().length > fit()}>
        <Line>{`${h.needs().length - fit()} more`}</Line>
      </Show>
    </Column>
  )
  return (
    <Frame
      tag="needs"
      home={h}
      title={one() ? called(first()?.env as Env) : undefined}
      badge={one() && urgent().length > 1 ? `${at() + 1} of ${urgent().length}` : undefined}
      tone={tone()}
      open={one() ? door()?.page : 'root'}
      params={one() ? door()?.params : undefined}
    >
      <Show when={h.size() !== 'S'} fallback={<Count urgent={urgent()} head={head()} lines={h.box().h < 95 ? 1 : 2} />}>
        <Show when={one()} fallback={<Rows />}>
          {(n) => (
            <>
              <Text role="strong" maxLines={2} testTag="need-title">
                {n().title}
              </Text>
              <Show when={room()}>
                <Line lines={room()} testTag="need-detail">
                  {n().detail}
                </Line>
              </Show>
              <Fill />
              <Row gap={8}>
                <Button
                  testTag="answer"
                  kind="primary"
                  small
                  onPress={() => {
                    const d = door()
                    if (d) void iii.nav.push(d.page, d.params)
                  }}
                >
                  {door()?.text}
                </Button>
                <Show when={urgent().length > 1}>
                  <Button
                    testTag="next"
                    kind="ghost"
                    small
                    onPress={() => setTurned(urgent()[(at() + 1) % urgent().length].key)}
                  >
                    Next
                  </Button>
                </Show>
              </Row>
            </>
          )}
        </Show>
      </Show>
    </Frame>
  )
}
/** How many, and whose: the smallest. */
function Count(props: { urgent: readonly Need[]; head: Head; lines: number }) {
  const n = () => props.urgent.length
  return (
    <Show
      when={n()}
      fallback={
        <Column weight={1} gap={8} justify="center">
          <StateMark state={props.head.mark} size={props.head.mark === 'well' ? 28 : 20} />
          <Text role="strong" maxLines={props.head.mark === 'well' ? 2 : 3} testTag="calm">
            {props.head.title}
          </Text>
        </Column>
      }
    >
      <Big testTag="count">{`${n()}${props.head.mark === 'unread' ? '+' : ''}`}</Big>
      <Text role="strong">{n() === 1 ? 'needs you' : 'need you'}</Text>
      <Line lines={props.lines}>{and([...new Set(props.urgent.map((x) => x.env.project))])}</Line>
    </Show>
  )
}

// ── Versions ────────────────────────────────────────────────────────────────

/** The version people get; in the medium one also the one on its way, stage by stage, while there is one. */
function ServingView() {
  const h = useHome(
    (e) => !!e.current || isGoing(e.latest),
    (e) => isGoing(e.latest),
  )
  const e = () => h.env() as Env
  const going = () => (isGoing(h.env()?.latest ?? null) ? h.env()?.latest : null)
  const at = () => going()?.stages.find((s) => s.status === 'running')
  return (
    <Frame
      tag="serving"
      home={h}
      none="Nothing is live yet"
      open={going() ? 'deploy' : 'env'}
      params={going() ? { env: e().id, id: going()?.id ?? '' } : { id: h.env()?.id ?? '', tab: 'deploys' }}
    >
      <Show
        when={h.size() !== 'S' && going()}
        fallback={
          <>
            <Row gap={12} align="end">
              <Release state={e().status === 'stopped' ? 'past' : 'live'} size="home" />
              <Text role="code" size={30} maxLines={1} testTag="number">
                {e().current ? `#${e().current?.number}` : 'none'}
              </Text>
              <Show when={h.size() !== 'S' && e().current}>
                {(d) => (
                  <Text role="small" tone="muted" weight={1} maxLines={2} testTag="serving-title">
                    {titleOf(d())}
                  </Text>
                )}
              </Show>
            </Row>
            <Fill />
            <Show
              when={!going() && e().current}
              fallback={<Line lines={2} testTag="on-its-way">{`#${going()?.number} is on its way`}</Line>}
            >
              {(d) => (
                <Line testTag="serving-for">
                  {e().status === 'stopped'
                    ? 'It is stopped'
                    : `serving for ${lasting(now() - (d().finishedAt ?? now()))}`}
                </Line>
              )}
            </Show>
          </>
        }
      >
        {(d) => (
          <>
            <Row gap={8} align="center">
              <Text role="strong" weight={1} maxLines={1} testTag="going">
                {`#${d().number} is going live`}
              </Text>
              <Timestamp at={d().startedAt ?? d().createdAt} style="elapsed" role="code" tone="muted" />
            </Row>
            <Line>{titleOf(d())}</Line>
            <Fill />
            <Column gap={4}>
              <Stages
                done={d().stages.filter((s) => s.status === 'passed' || s.status === 'skipped').length}
                of={d().stages.length}
                label={doing(d())}
              />
              <Line testTag="going-at">{`It is ${doing(d())}${at()?.detail ? `, ${at()?.detail?.replace('/', ' of ')}` : ''}`}</Line>
            </Column>
          </>
        )}
      </Show>
    </Frame>
  )
}

// ── The day ─────────────────────────────────────────────────────────────────

const counted = (e: Env): boolean => online(e) && isCounted(e.bars)

function DayView() {
  const h = useHome(counted)
  const e = () => h.env() as Env
  const hue = createMemo(() => huesOf(h.world.projects()))
  const read = useRead<Bars>(() => (h.env() ? trafficAsk(e()) : null))
  const versions = useRead<readonly Deployment[]>(() => (h.env() ? deploymentsAsk(e()) : null))
  const bars = () => read().value ?? e().bars
  const span = () => ({ from: bars().from, to: bars().from + bars().requests.length * bars().every })
  /** What the words and the versions over it leave. */
  const tall = () => h.box().h - (isLow(h.box().h) ? 56 : 64)
  return (
    <Frame
      tag="day"
      home={h}
      none="No visits are counted"
      aside="24 hours"
      open="env"
      params={{ id: h.env()?.id ?? '' }}
    >
      <Line tone={dayText(e(), bars()).includes('failed') ? 'danger' : 'secondary'} testTag="day-text">
        {dayText(e(), bars())}
      </Line>
      <Show when={versions().value}>
        {(all) => (
          <Marks
            small
            versions={all().filter((d) => (d.finishedAt ?? 0) >= span().from && ['ready', 'failed'].includes(d.status))}
            span={span()}
            serving={e().current?.id ?? null}
          />
        )}
      </Show>
      <DayBars
        bars={bars()}
        hue={hue()(e().projectId)}
        height={Math.max(30, tall())}
        at={null}
        label={`${called(e())}, 24 hours`}
      />
    </Frame>
  )
}

const LANE = 32
function EveryoneView() {
  const h = useHome()
  const w = () => h.world
  const hue = createMemo(() => huesOf(w().projects()))
  const all = createMemo(() => worstFirst(w().envs(), w()))
  const fit = () => lanesIn(all().length, h.box().h, LANE)
  return (
    <Frame tag="everyone" home={h} aside="24 hours" open="day">
      <Column>
        <Each of={all().slice(0, fit())} id={(e) => e.id} first={10}>
          {(e) => (
            <Row gap={8} align="center" height={LANE} testTag={`lane:${e().id}`}>
              <StateMark state={w().state(e())} />
              <Text role="small" width={h.size() === 'XL' ? 180 : 116} maxLines={1}>
                {e().production ? e().project : called(e())}
              </Text>
              <Column weight={1}>
                <Show
                  when={isCounted(e().bars)}
                  fallback={<Line tone={toneOf(w().state(e()))}>{briefly(e(), w().state(e()), w())}</Line>}
                >
                  <DayBars bars={e().bars} hue={hue()(e().projectId)} height={LANE - 8} at={null} label={called(e())} />
                </Show>
              </Column>
              <Text role="codeSmall" tone="muted" maxLines={1}>
                {e().current ? `#${e().current?.number}` : ''}
              </Text>
            </Row>
          )}
        </Each>
        <Show when={all().length > fit()}>
          <Line>{`${all().length - fit()} more`}</Line>
        </Show>
      </Column>
    </Frame>
  )
}

function SpeedView() {
  const h = useHome(counted)
  const hue = createMemo(() => huesOf(h.world.projects()))
  const read = useRead<Bars>(() => (h.env() ? trafficAsk(h.env() as Env) : null))
  const speed = createMemo(() => {
    const b = read().value
    const hour = b && hourOf(b, null)
    return b && hour ? speedOf(b, hour.from, hour.to) : null
  })
  const dots = createMemo(() => {
    const s = speed()
    return s && marksOf(s, h.box().w, h.box().h - 26)
  })
  return (
    <Frame
      tag="speed"
      home={h}
      none="No visits are counted"
      from={read()}
      empty={read().value && !speed() ? 'Nobody came in the last hour' : null}
      open="speed"
      params={{ id: h.env()?.id ?? '' }}
    >
      <Show when={dots()}>
        {(d) => {
          const layer = (color: Parameters<typeof Boxes>[0]['color'], of: readonly Rect[]) => (
            <Show when={of.length}>
              <Boxes color={color} width={h.box().w} height={d().height} of={of} />
            </Show>
          )
          return (
            <Box>
              {layer(hue()(h.env()?.projectId ?? '') as 'blue', d().quick)}
              {layer('grey', d().slow)}
              {layer('amber', d().late)}
            </Box>
          )
        }}
      </Show>
      <Fill />
      <Line lines={2} testTag="speed-text">{`${speed() ? quickOf(speed() as never) : 0} of 100 within 0.3 s`}</Line>
    </Frame>
  )
}

// ── Its machines, its queue ─────────────────────────────────────────────────

const HOURS = 3
function MemoryView() {
  const h = useHome(online)
  const ask = <T,>(of: (e: Env) => T): T | null => (h.env() ? of(h.env() as Env) : null)
  const hue = createMemo(() => huesOf(h.world.projects()))
  const machines = useRead<Machines>(() => ask(machinesAsk))
  const usage = useRead<Usage>(() => ask(usageAsk))
  const vitals = useRead<Vitals>(() => ask(vitalsAsk))
  const full = createMemo(() => {
    const [groups, { value: u, error }] = [machines().value?.groups ?? [], usage()]
    const at = u && endOf(u)
    if (!u || at === null) return null
    // As it was when it was read, by iii cloud's clock: what can't be read any more isn't empty, it is old.
    const used = (m: (typeof groups)[number]) => usedOf(u, vitals().value, m, at - HOURS * HOUR, at)
    const looping = (vitals().value?.workers ?? []).filter((w) => w.looping).map((w) => w.worker)
    const m = firstOf(groups, used, looping)
    const of = m && used(m)
    const share = of && fullness(of, null)
    return m && of && share !== null ? { m, of, share, left: error ? null : fullIn(of) } : null
  })
  const from = () => (machines().value ? usage() : machines())
  /** How high it is full, with the line that says so. */
  const level = () => 2 + Math.max(1, Math.round((full()?.share ?? 0) * (h.box().h - 2)))
  const color = () => hue()(h.env()?.projectId ?? '') as InkColor
  /** What is said of it in two lines at most, and in one where there is no room for more. */
  const words = (f: { m: Parameters<typeof whoIn>[0]; of: { limit: number }; left: number | null }, lines: number) => {
    const [who, whole] = [whoIn(f.m), `${whoIn(f.m)}, of ${bytes(f.of.limit)}`]
    if (f.left === null) return lines > 1 || whole.length * 6.4 <= h.box().w - 16 ? whole : who
    if (lines === 1) return f.left < MINUTE ? 'Full by now' : `Full in ${short(f.left)}`
    // In little width, when it is full is worth more than of how much.
    return `${h.box().w < 160 ? who : whole}. ${f.left < MINUTE ? 'Full by now' : `Full in about ${lasting(f.left)}`}`
  }
  const at = createMemo(() => {
    const f = full()
    const long = f ? words(f, 2).length * 6.4 > h.box().w - 16 : false
    return vesselOf(h.box().h, level(), long ? 2 : 1)
  })
  return (
    <Frame
      tag="memory"
      home={h}
      none="Nothing is running"
      from={from()}
      empty={usage().value && !full() ? 'Its memory isn’t read' : null}
      open="machines"
      params={{ id: h.env()?.id ?? '' }}
    >
      <Show when={full()}>
        {(f) => {
          const Share = () => (
            <Big size={at().size} testTag="share">
              {`${Math.round(f().share * 100)}%`}
            </Big>
          )
          const Words = () => (
            <Line lines={at().lines} tone="default" testTag="memory-text">
              {words(f(), at().lines)}
            </Line>
          )
          return (
            // The vessel: as full as its machine, from the ground up.
            <Box width={-1} weight={1}>
              <Column width={-1} height={-1} justify="end">
                <Boxes color={color()} width={h.box().w} height={2} />
                <Boxes
                  color={color()}
                  tint
                  width={h.box().w}
                  height={level() - 2}
                  of={[{ x: 0, y: 0, w: h.box().w, h: level() - 2 }]}
                />
              </Column>
              <Column width={-1} height={-1} padding={[0, 8]} justify="end">
                <Show when={at().over > 0}>
                  <Share />
                </Show>
                <Show when={at().over > 1}>
                  <Words />
                </Show>
                <Column height={level()} padding={[0, 0, at().over > 1 ? 0 : 3, 0]} justify="end" testTag="inside">
                  <Show when={at().over < 1}>
                    <Share />
                  </Show>
                  <Show when={at().over < 2}>
                    <Words />
                  </Show>
                </Column>
              </Column>
            </Box>
          )
        }}
      </Show>
    </Frame>
  )
}

function QueueView() {
  const h = useHome(online)
  const read = useRead<readonly Store[]>(() => (h.env() ? storesAsk(h.env() as Env) : null))
  const all = createMemo(() => (read().value ?? []).filter((s) => s.kind === 'queue'))
  const isRead = (s: Store) => typeof s.read?.waiting === 'number'
  const queue = createMemo(
    () =>
      all()
        .filter(isRead)
        .sort((a, b) => (b.read?.waiting ?? 0) - (a.read?.waiting ?? 0))[0] ?? null,
  )
  /** One of its queues that nobody read: nothing is said of it but that. */
  const other = () => all().find((s) => !isRead(s) && !s.external)
  const n = () => queue()?.read?.waiting ?? 0
  /** iii cloud says only how many wait now: how it grew is what this device saw. */
  const [seen, setSeen] = createSignal<readonly Seen[]>([])
  createEffect(() => {
    const [env, q] = [h.env(), queue()]
    if (!env || !q?.read) return
    const [key, now] = [`queue ${env.id} ${q.id}`, [q.read.at, q.read.waiting ?? 0] as const]
    void iii.storage
      .get(key)
      .then(readSeen, () => [])
      .then((before) => {
        const all = seenNow(before, now)
        setSeen(all)
        return iii.storage.set(key, all as never)
      })
      .catch(() => undefined)
  })
  const grown = createMemo(() => grownOf(seen(), now()))
  /** Who takes them, or since when nobody knows. */
  const foot = (): { text: string; tone?: Tone } | null => {
    const q = queue()
    if (!q?.read) return null
    if (readLate(q, now())) return { text: `read ${lasting(now() - q.read.at)} ago` }
    if (q.read.taken) return { text: `${grouped(q.read.taken)} worked on` }
    if (n()) return q.read.taken === 0 ? { text: 'Nobody takes them', tone: 'danger' } : null
    return { text: other() ? `${other()?.alias} wasn’t read yet` : 'Nothing is behind' }
  }
  /** How tall its bars are; null: they aren't drawn. */
  const bars = () => (grown() ? queueBars(grouped(n()), h.box()) : null)
  const Words = () => (
    <Line lines={2} testTag="queue-text">{`${n() === 1 ? 'waits' : 'wait'} in ${queue()?.alias}`}</Line>
  )
  return (
    <Frame
      tag="queue"
      home={h}
      none="Nothing is running"
      from={read()}
      empty={
        queue()
          ? null
          : other()
            ? 'It wasn’t read yet'
            : all().length
              ? 'Its queue is on a machine of its own'
              : 'It has no queue'
      }
      open="data"
      params={{ id: h.env()?.id ?? '' }}
    >
      <Row gap={8} align="center">
        <Big size={bars() ? 32 : 40} testTag="waiting">
          {grouped(n())}
        </Big>
        <Show when={bars()}>
          <Column weight={1}>
            <Words />
          </Column>
        </Show>
      </Row>
      <Show when={!bars()}>
        <Words />
      </Show>
      <Fill />
      <Show when={bars()}>
        {(tall) => (
          <Column>
            <Chart
              kind="bar"
              width={-1}
              height={tall() as number}
              series={grown() as number[]}
              tones={(grown() ?? []).map(() => 'secondary')}
              zeros
              a11yLabel="How many waited, over two hours"
            />
            <Text role="small" tone="faint" align="end" maxLines={1} testTag="seen-here">
              seen from this device
            </Text>
          </Column>
        )}
      </Show>
      <Show when={foot()}>
        {(f) => (
          <Line tone={f().tone} testTag="taken">
            {f().text}
          </Line>
        )}
      </Show>
    </Frame>
  )
}

// ── The log ─────────────────────────────────────────────────────────────────

function RepeatsView() {
  const h = useHome(online)
  const able = () => h.world.can(FN.said)
  const read = useRead<Told>(() =>
    h.env() && able() ? saidAsk(h.env() as Env, { hours: HOURS }, { problems: true }) : null,
  )
  const all = () => (read().value?.sentences ?? []).filter((s) => s.state !== 'gone')
  const shown = () =>
    all().slice(
      0,
      h.size() === 'M'
        ? 1
        : fitting(
            all().map((s) => drawnText(s)),
            h.box().w,
            h.box().h,
          ),
    )
  /** In the medium one, what the first is answered with. */
  const one = () => (h.size() === 'M' ? all()[0] : null)
  return (
    <Frame
      tag="repeats"
      home={h}
      none="Nothing is running"
      from={able() ? read() : undefined}
      empty={all().length ? null : able() ? nothingWrong(read().value, HOURS) : TOO_OLD}
      aside="what the log repeats"
      open="logs"
      params={{ id: h.env()?.id ?? '' }}
    >
      <Each of={shown()} id={(s) => s.id}>
        {(s) => (
          <Column gap={2} testTag={`said:${s().id}`}>
            <Row gap={8} align="center">
              <Line>{s().worker ?? 'iii'}</Line>
              <Show when={s().state === 'new'}>
                <Line tone="warning">new</Line>
              </Show>
              <Fill />
              <Text role="codeSmall" maxLines={1}>{`× ${grouped(s().count)}`}</Text>
            </Row>
            <Text role="codeSmall" tone={s().level === 'error' ? 'danger' : 'warning'} maxLines={2}>
              {drawnText(s())}
            </Text>
          </Column>
        )}
      </Each>
      <Show when={one()}>
        {(s) => (
          <>
            <Fill />
            <Row gap={8}>
              <Show when={s().sample?.trace}>
                <Button
                  testTag="its-request"
                  small
                  onPress={() =>
                    void iii.nav.push('request', {
                      id: h.env()?.id ?? '',
                      trace: s().sample?.trace ?? '',
                      at: s().sample?.at ?? null,
                    })
                  }
                >
                  Its request
                </Button>
              </Show>
              <Show when={h.world.canHand()}>
                <Button
                  testTag="hand-over"
                  small
                  onPress={() =>
                    void iii.nav.push('env', { id: h.env()?.id ?? '', at: s().sample?.at ?? s().last ?? null })
                  }
                >
                  Hand to an agent…
                </Button>
              </Show>
            </Row>
          </>
        )}
      </Show>
    </Frame>
  )
}

// ── The week ────────────────────────────────────────────────────────────────

/** Every project's deployments of seven days, each at its time: the taller, the longer it took. */
function WeekView() {
  const h = useHome()
  const from = createMemo(() => now() - WEEK)
  const hue = createMemo(() => huesOf(h.world.projects()))
  /** Only where something went up in these days. */
  const moved = createMemo(() => h.world.envs().filter((e) => (newestOf(e)?.createdAt ?? 0) >= from()))
  const reads = useReads<readonly Sent[]>(() =>
    moved().map((e) => sentAsk(e, () => h.world.envs().find((x) => x.id === e.id) ?? e)),
  )
  const read = (e: Env) => reads().get(`sent ${e.id}`)
  /** Whose week can't be told: a team that wasn't read, and an environment that refuses. */
  const silent = createMemo(() => [
    ...unseenIn(h.world),
    ...moved()
      .filter((e) => read(e)?.error && !read(e)?.value)
      .map((e) => called(e)),
  ])
  /** Told once every one of them answered, or refused. */
  const all = createMemo((): Kept<WeekTold> => {
    const kept = moved().map(read)
    const failed = kept.find((k) => k?.error)
    const at = Math.min(...kept.flatMap((k) => (k?.at ? [k.at] : [])))
    return {
      value: kept.some((k) => !k?.value && !k?.error)
        ? null
        : weekOf(
            moved().map((e) => ({
              env: e,
              sent: joined(
                read(e)?.value ?? [],
                [e.current, e.latest].flatMap((d) => (d ? [sentOf(d)] : [])),
                from(),
              ),
            })),
            silent().length > 0,
          ),
      at: Number.isFinite(at) ? at : null,
      error: failed?.error ?? null,
    }
  })
  const told = () => all().value?.bars ?? []
  const place = createMemo(() =>
    laid(
      told().map((b) => b.sent.at),
      { from: from(), to: now() },
      h.box().w,
    ),
  )
  const wide = () => place().each - (place().each > 6 ? 3 : 1)
  const tall = () => Math.max(48, h.box().h - 92)
  const shares = createMemo(() => tallOf(told()))
  const bars = createMemo(() =>
    place().at.map(({ i, x }) => ({ ...told()[i], x, tall: Math.round(18 + shares()[i] * (tall() - 18)) })),
  )
  return (
    <Frame tag="week" home={h} from={all()} open="root">
      <Text role="strong" maxLines={1} testTag="week-title">
        {all().value?.title}
      </Text>
      <Line lines={2} testTag="week-text">
        {silent().length
          ? `Couldn’t read ${and(silent(), 3)}`
          : `${all().value?.detail ?? ''}${place().cut ? ` Of a day, the newest ${place().cut} are drawn.` : ''}`}
      </Line>
      <Fill />
      <Row width={-1} height={tall()} align="end" a11yLabel={all().value?.title}>
        {along(
          bars().flatMap((b, i) => [
            <Spacer size={b.x - (i ? bars()[i - 1].x + wide() : 0)} />,
            <Boxes
              color={b.went === 'failed' ? 'red' : (hue()(b.env.projectId) as InkColor)}
              width={wide()}
              height={b.tall}
              of={iOf(b.went, wide(), b.tall)}
            />,
          ]),
        )}
      </Row>
      <Axis span={{ from: from(), to: now() }} at={null} every={DAY} />
    </Frame>
  )
}

// ── On Home ─────────────────────────────────────────────────────────────────

/** Chosen in the widget's own form; until then it is told by itself what it is about. */
const about = {
  [CHOICE]: param.from('iii-cloud::environments::options', { label: 'Environment', default: ANY }),
}
type Sizes = Parameters<typeof defineWidget>[0]['sizes']
/** Seen without hurry: whatever they ask is asked as rarely as Home needs it. */
const on = (title: string, icon: string, blurb: string, sizes: Sizes, View: () => JSX.Element, ofOne = true) =>
  defineWidget({
    title,
    icon,
    blurb,
    sizes,
    size: sizes[0],
    ...(ofOne ? { params: about } : {}),
    view: () => (
      <Calmly.Provider value={true}>
        <View />
      </Calmly.Provider>
    ),
  })

export const widgets = {
  needs: on(
    'Needs you',
    'bell',
    'What fails or waits for you, and the way to answer it',
    ['M', 'S', 'L'],
    NeedsView,
    false,
  ),
  serving: on('What serves', 'rocket', 'The version people get, and the one on its way', ['S', 'M'], ServingView),
  day: on(
    'Its day',
    'chart-column',
    'The visits of 24 hours, what failed, and when versions went live',
    ['M', 'L'],
    DayView,
  ),
  everyone: on('Everyone’s day', 'layers', 'Every environment on the same 24 hours', ['L', 'XL'], EveryoneView, false),
  speed: on('How fast', 'gauge', 'Of 100 visits, how many are answered within 0.3 s', ['S'], SpeedView),
  memory: on('Memory', 'memory-stick', 'The fullest machine, and when it would be full', ['S'], MemoryView),
  week: on('This week', 'calendar', 'What every project sent up in seven days', ['L', 'XL'], WeekView, false),
  repeats: on(
    'What the log repeats',
    'scroll-text',
    'What goes wrong over and over, once each',
    ['L', 'M'],
    RepeatsView,
  ),
  queue: on('Its queue', 'inbox', 'How many messages wait, and whether anybody takes them', ['S'], QueueView),
}
