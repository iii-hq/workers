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
  fallsText,
  firstOf,
  fullIn,
  fullness,
  isFalling,
  type Machine,
  type Machines,
  readMachines,
  roomPast,
  roomTrouble,
  sizeText,
  spaceTitle,
  type Talk,
  type Used,
  usedOf,
} from '../model/machines'
import { holds, readStores, type Store, storeName, underIt } from '../model/stores'
import { shortName } from '../model/text'
import { MINUTE, percent, SECOND, short } from '../model/words'
import { type Ask, again, cloudAsk, envPath, type Kept, useRead, vitalsAsk, type World } from '../store'
import { MomentLine } from './clock'
import { DayAxis, DayMarks, Memory, type Place, RequestsChart } from './moment'
import { Heading, How, Small, StateMark } from './parts'
import { useSoon } from './soon'

type At = Parameters<typeof envPath>[0]
export const machinesAsk = (e: At): Ask<Machines> =>
  cloudAsk(`machines ${e.id}`, 30 * SECOND, `${envPath(e)}/machines`, readMachines)
export const storesAsk = (e: At): Ask<readonly Store[]> =>
  cloudAsk(`stores ${e.id}`, 2 * MINUTE, `${envPath(e)}/resources`, (raw) => readStores(raw, e.id))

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
    return new Map(
      groups().map((g) => [
        g.name,
        usage ? usedOf(usage, vitals(), g, from, to, place.env().current?.finishedAt) : null,
      ]),
    )
  })
  const looping = createMemo(() => (vitals()?.workers ?? []).filter((w) => w.looping).map((w) => w.worker))
  const of = (m: Machine) => used().get(m.name) ?? null
  useSoon(
    () => groups().some((g) => g.waits || (g.change && g.change.state !== 'failed')) || busyEngine(machines().value),
    // Only what tells it: the rest of the environment doesn't change by it.
    () => again((k) => k === machinesAsk(place.env()).key || k === vitalsAsk(place.env()).key),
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
interface Whose {
  env: Env
  hue: Hue
  world: World
}
export const Over = (props: Whose) => (
  <Column padding={[10, 16, 0, 16]}>
    <How env={props.env} hue={props.hue} world={props.world} />
  </Column>
)
export const Bare = (props: Whose & { tag: string; icon: string; title: string; text: string }) => (
  <Column weight={1}>
    <Over {...props} />
    <EmptyState testTag={props.tag} icon={props.icon} title={props.title} description={props.text} />
  </Column>
)

/** What is wrong, or that nothing is, over the building. */
export function HouseTitle(props: { house: House; big: number }) {
  const h = () => props.house
  const p = () => h().place
  const stopped = () => h().machines().value?.running === false
  const trouble = createMemo(() => {
    const m = h().first()
    return m && !stopped() ? roomTrouble(m, h().used(m), h().looping(), !!p().usage().error) : null
  })
  const all = () => p().deployments().value ?? []
  const past = () => {
    const m = h().first()
    return m && !stopped() ? roomPast(m, h().used(m), p().vitals().value, all()) : null
  }
  const title = () => {
    if (stopped()) return 'Nobody is in'
    const { value, error } = p().usage()
    return trouble() ?? past() ?? spaceTitle(h().groups(), h().used, value === null && !error)
  }
  const why = () => {
    const m = h().first()
    const u = m && h().used(m)
    if (!m || !(trouble() ?? past())) return null
    return [m.own ? null : `Group ${m.title}`, fallsText(u, p().vitals().value, m, all())].filter((x) => x).join('. ')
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
export function Sky(props: { house: House; height: number; width: number }) {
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
      <DayMarks place={p()} width={props.width} />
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
            const ms = at() === null && u() && !p().usage().error && !isEmpty(h()) ? fullIn(u() as Used) : null
            return ms === null ? null : ms < MINUTE ? 'full any moment' : `full in ${short(ms)}`
          }
          const bad = () => (!isEmpty(h()) && isFalling(u())) || (full() ?? 0) >= 0.9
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
                <Text role="codeSmall" tone="muted" maxLines={2} weight={1} testTag={`full:${m.name}`}>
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
