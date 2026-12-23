/**
 * An environment cut open, as a building: the address on top with who comes
 * in, each group a room as high as its memory, and what it keeps below.
 */

import {
  type Accessor,
  Button,
  Card,
  Chip,
  Column,
  createMemo,
  EmptyState,
  For,
  type Hue,
  Icon,
  iii,
  Row,
  Show,
  Text,
} from '@iii-dev/native-ui'
import type { Env, Vitals } from '../model/api'
import {
  ALL_WELL,
  buildingTitle,
  fallsText,
  firstOf,
  fullIn,
  fullness,
  type Machine,
  type Machines,
  readMachines,
  sizeText,
  type Talk,
  type Used,
  usedOf,
} from '../model/machines'
import { readStores, type Store, storeName } from '../model/stores'
import { shortName } from '../model/text'
import { servedAt } from '../model/versions'
import { bytes, grouped, MINUTE, many, percent, Refusal, SECOND, short } from '../model/words'
import { type Ask, againEnv, cloud, envPath, type Kept, now, useRead, type World } from '../store'
import { MomentLine } from './clock'
import { DayAxis, DayMarks, Memory, type Place, RequestsChart } from './moment'
import { Heading, How, Small, StateMark } from './parts'
import { useSoon } from './soon'

type At = Parameters<typeof envPath>[0]
const known = <T,>(value: T | null): T => {
  if (value === null) throw new Refusal('UNREADABLE', 'iii cloud answered something this version can’t read')
  return value
}
export const machinesAsk = (e: At): Ask<Machines> => ({
  key: `machines ${e.id}`,
  every: 30 * SECOND,
  run: async () => known(readMachines(await cloud(`${envPath(e)}/machines`))),
})
export const storesAsk = (e: At): Ask<readonly Store[]> => ({
  key: `stores ${e.id}`,
  every: 2 * MINUTE,
  run: async () => known(readStores(await cloud(`${envPath(e)}/resources`), e.id)),
})

/** What the rooms are drawn from. */
export interface House {
  place: Place
  machines: Accessor<Kept<Machines>>
  groups: Accessor<readonly Machine[]>
  used: (m: Machine) => Used | null
  /** The workers that keep restarting. */
  looping: Accessor<readonly string[]>
  /** The one to look at first. */
  first: Accessor<Machine | null>
}
export function useHouse(place: Place): House {
  const machines = useRead<Machines>(() => machinesAsk(place.env()))
  const groups = createMemo(() => machines().value?.groups ?? [])
  const vitals = () => place.vitals().value
  const used = createMemo(() => {
    const usage = place.usage().value
    const { from, to } = place.span()
    return new Map(groups().map((g) => [g.name, usage ? usedOf(usage, vitals(), g, from, to) : null]))
  })
  const looping = createMemo(() => (vitals()?.workers ?? []).filter((w) => w.looping).map((w) => w.worker))
  const of = (m: Machine) => used().get(m.name) ?? null
  useSoon(
    () => groups().some((g) => g.waits || (g.change && g.change.state !== 'failed')) || busyEngine(machines().value),
    () => againEnv(place.env().id),
  )
  return {
    place,
    machines,
    groups,
    used: of,
    looping,
    first: createMemo(() => firstOf(groups(), of, looping())),
  }
}
/** Stopped, and looked at now: nobody is in it, whatever was read a moment ago. */
export const isEmpty = (h: House): boolean => h.machines().value?.running === false && h.place.at() === null
const busyEngine = (m: Machines | null): boolean => m?.engine.status === 'restarting'

/** Where there is nothing to draw: which environment it is, and why. */
export const Bare = (props: {
  env: Env
  hue: Hue
  world: World
  tag: string
  icon: string
  title: string
  text: string
}) => (
  <Column weight={1}>
    <Column padding={[10, 16, 0, 16]}>
      <How env={props.env} hue={props.hue} world={props.world} />
    </Column>
    <EmptyState testTag={props.tag} icon={props.icon} title={props.title} description={props.text} />
  </Column>
)

/** What is wrong, or that nothing is, over the building. */
export function HouseTitle(props: { house: House; big: number }) {
  const h = () => props.house
  const p = () => h().place
  const title = () => {
    if (h().machines().value?.running === false) return 'Nobody is in'
    const m = h().first()
    return buildingTitle(m, m && h().used(m), h().looping(), now())
  }
  const why = () => {
    const m = h().first()
    const u = m && h().used(m)
    const live = u?.falls.length ? servedAt(p().deployments().value ?? [], u.falls[0]) : null
    if (!m || title() === ALL_WELL || h().machines().value?.running === false) return null
    return [m.own ? null : `Group ${m.title}`, fallsText(u, p().vitals().value, m, live)].filter((x) => x).join('. ')
  }
  return (
    <Column gap={4}>
      <How env={p().env()} hue={p().hue()} world={p().world} since={p().since()} />
      <Text role="title" size={props.big} maxLines={3} testTag="house-title">
        {title()}
      </Text>
      <Small visible={!!why()} testTag="house-why">
        {why() ?? ''}
      </Small>
    </Column>
  )
}

/** Who comes in, by the quarter of an hour; a tap shows the rooms then. */
export function Sky(props: { house: House; height: number }) {
  const p = () => props.house.place
  const host = () =>
    p()
      .env()
      .url?.replace(/^https?:\/\//, '')
      .replace(/\/.*$/, '')
  return (
    <Column gap={6} testTag="sky">
      <Row gap={8} align="center">
        <Icon name="globe" size={16} tone="muted" />
        <Text role="smallStrong" maxLines={1} overflow="middle" weight={1}>
          {host() ?? 'No address'}
        </Text>
        <MomentLine at={p().at()} every={p().bars().every} onNow={() => p().setAt(null)} />
      </Row>
      <DayMarks place={p()} />
      <RequestsChart place={p()} height={props.height} />
      <DayAxis place={p()} />
    </Column>
  )
}

/** The way to how fast it answers, where its requests are counted. */
export const SpeedButton = (props: { place: Place }) => (
  <Row visible={props.place.bars().asOf !== null}>
    <Button
      testTag="open-speed"
      kind="ghost"
      small
      trailingIcon="chevron-right"
      onPress={() => void iii.nav.push('speed', { id: props.place.env().id, at: props.place.at() ?? 0 })}
    >
      How fast it answers
    </Button>
  </Row>
)

/** A bigger machine is a higher room. */
const high = (limit: number | null, by: number): number =>
  Math.round((36 + 18 * Math.max(0, Math.log2((limit ?? 0) / (500 * 1024 * 1024)))) * by)

/** How a worker is; undefined: not read, or nobody is in. */
export const stateOf = (h: House, worker: string) =>
  isEmpty(h) ? undefined : h.place.vitals().value?.workers.find((w) => w.worker === worker)
const markOf = (w: Vitals['workers'][number] | undefined) =>
  !w ? 'unread' : w.looping ? 'failing' : w.ready ? 'well' : 'part'

export function Rooms(props: {
  house: House
  group: string | null
  worker: string | null
  /** Who the worker shares requests with. */
  talks: readonly Talk[]
  by: number
  onGroup: (name: string) => void
  onWorker: (worker: string) => void
}) {
  const h = () => props.house
  const p = () => h().place
  const at = () => p().at()
  return (
    <Column gap={4} testTag="rooms">
      <For each={h().groups()}>
        {(m) => {
          const u = createMemo(() => h().used(m))
          const full = () => (isEmpty(h()) ? null : fullness(u(), at()))
          const left = () => {
            const ms = at() === null && u() && !isEmpty(h()) ? fullIn(u() as Used, now()) : null
            return ms === null ? null : ms < MINUTE ? 'full any moment' : `full in ${short(ms)}`
          }
          const bad = () => (!isEmpty(h()) && !!u()?.falls.length) || (full() ?? 0) >= 0.9
          return (
            <Card
              testTag={`room:${m.name}`}
              tone={bad() ? 'danger' : undefined}
              selected={props.group === m.name}
              gap={8}
              onPress={() => props.onGroup(m.name)}
            >
              <Row gap={8} align="center">
                <Text role="strong" maxLines={1}>
                  {shortName(m.title)}
                </Text>
                <Text role="codeSmall" tone="muted" maxLines={1} weight={1} testTag={`full:${m.name}`}>
                  {m.later
                    ? 'from the next deploy on'
                    : `${full() === null ? '' : `${percent(full() ?? 0, 1)} of `}${sizeText(m.size)}`}
                </Text>
                <Text role="codeSmall" tone="danger" maxLines={1} visible={!!left()} testTag={`left:${m.name}`}>
                  {left() ?? ''}
                </Text>
                <Icon name="chevron-right" size={14} tone="muted" />
              </Row>
              <Show when={u()?.readings.some((r) => r !== null) && !m.later && !isEmpty(h())}>
                <Memory
                  usage={p().usage().value}
                  vitals={p().vitals().value}
                  span={p().span()}
                  at={at()}
                  group={m}
                  height={high(m.limit, props.by)}
                />
              </Show>
              <Row gap={6} wrap>
                <For each={m.workers}>
                  {(w) => {
                    const v = () => stateOf(h(), w)
                    const talk = () => props.talks.find((t) => t.who === w)
                    return (
                      <Chip
                        testTag={`worker:${w}`}
                        text={shortName(w, 28)}
                        icon={
                          talk()
                            ? 'arrow-left-right'
                            : (
                                {
                                  failing: 'square',
                                  well: 'circle-check',
                                  part: 'circle-minus',
                                  unread: 'circle',
                                } as const
                              )[markOf(v())]
                        }
                        tone={v()?.looping || talk()?.failed ? 'danger' : talk() ? 'accent' : undefined}
                        selected={props.worker === w}
                        a11yLabel={`${w}${v()?.looping ? ', keeps restarting' : v()?.ready ? ', ready' : ''}`}
                        onPress={() => props.onWorker(w)}
                      />
                    )
                  }}
                </For>
              </Row>
            </Card>
          )
        }}
      </For>
    </Column>
  )
}

/** The state of one worker as a shape. */
export const WorkerMark = (props: { house: House; worker: string }) => (
  <StateMark state={markOf(stateOf(props.house, props.worker))} />
)

/** What is kept whoever is in, two and two. */
export function Cellar(props: { house: House; onStore: (s: Store) => void }) {
  const stores = useRead<readonly Store[]>(() => storesAsk(props.house.place.env()))
  const all = () => stores().value ?? []
  const pairs = createMemo(() => all().flatMap((_, i) => (i % 2 ? [] : [all().slice(i, i + 2)])))
  return (
    <Show when={all().length || stores().error}>
      <Column gap={8} testTag="cellar">
        <Heading title="WHAT IT KEEPS" aside={stores().error ? `couldn’t be read again` : undefined} />
        <For each={pairs()}>
          {(pair) => (
            <Row gap={8} align="stretch">
              <For each={pair}>
                {(s) => (
                  <Card weight={1} testTag={`store:${s.id}`} gap={2} onPress={() => props.onStore(s)}>
                    <Small maxLines={1}>{storeName(s, all())}</Small>
                    <Text role="heading" maxLines={1}>
                      {holds(s)}
                    </Text>
                    <Small maxLines={1}>{underIt(s)}</Small>
                  </Card>
                )}
              </For>
            </Row>
          )}
        </For>
      </Column>
    </Show>
  )
}
/** What it holds, as one figure. */
export const holds = (s: Store): string =>
  s.external
    ? 'elsewhere'
    : s.kind === 'queue' && s.read?.waiting !== null && s.read
      ? s.read.waiting
        ? grouped(s.read.waiting)
        : 'Empty'
      : s.read
        ? bytes(s.read.bytes)
        : s.memory
          ? bytes(s.memory)
          : 'not read yet'
export const underIt = (s: Store): string => {
  if (s.external) return 'on a machine of its own'
  if (s.readOnly) return 'takes nothing more'
  if (s.kind === 'queue') return s.read ? (s.read.waiting ? 'wait in it' : 'nothing waits') : ''
  if (s.kind === 'state') return 'of memory'
  if (s.kind === 'storage') return s.read?.files === null || !s.read ? '' : many(s.read.files, 'file')
  return s.read?.sessions === null || !s.read ? '' : `${grouped(s.read.sessions)} open`
}
/** Both in one line: "17 MiB in 38 files". */
export const heldText = (s: Store): string => {
  const [much, under] = [holds(s), underIt(s)]
  if (!under) return much
  if (s.readOnly) return `${much}, and it ${under}`
  if (s.kind === 'queue') return s.read?.waiting ? `${much} ${under}` : 'Nothing waits in it'
  if (s.kind === 'storage') return `${much} in ${under}`
  return s.kind === 'state' ? `${much} ${under}` : `${much}, ${under}`
}
