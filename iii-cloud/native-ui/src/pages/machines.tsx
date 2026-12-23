/** The environment cut open: who comes in, each group as a room, what it keeps, and one room or worker beside it. */

import {
  type Accessor,
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  type Hue,
  iii,
  type JsonObject,
  Row,
  Scroll,
  Show,
  Spinner,
  untrack,
} from '@iii-dev/native-ui'
import type { Env } from '../model/api'
import type { LogLine } from '../model/logs-lines'
import { talksOf } from '../model/machines'
import { why } from '../model/words'
import { useRead, useWorld, type World } from '../store'
import { EnvFrame } from '../ui/envframe'
import { Bare, Cellar, type House, HouseTitle, Rooms, Sky, SpeedButton, useHouse } from '../ui/house'
import { Steps, usePlaceOf } from '../ui/moment'
import { BackButton } from '../ui/need'
import { Choice, Deed, Deeds, EnvTag, low, room, Small, share } from '../ui/parts'
import { RoomView, talkAsk, WorkerView } from '../ui/room'

const HOURS = 6
const PANEL = 340

export function MachinesPage(props: { params: JsonObject }) {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  return (
    <EnvFrame testTag="machines" world={world} id={id()} tab="machines" onSelect={setId}>
      {(e, hue) => (
        <Show when={e().id} keyed>
          {(_id: string) => <Building world={world} env={e} hue={hue} />}
        </Show>
      )}
    </EnvFrame>
  )
}

/** Until the machines are read, or why they aren't. */
function Read(props: { house: House; children: Element }) {
  const kept = () => props.house.machines()
  const at = () => ({ env: props.house.place.env(), hue: props.house.place.hue(), world: props.house.place.world })
  return (
    <Show
      when={kept().value}
      fallback={
        <Show
          when={kept().error}
          fallback={
            <Column padding={32} align="center">
              <Spinner />
            </Column>
          }
        >
          {(e) => (
            <Bare
              {...at()}
              tag="machines-failed"
              icon="server"
              title="Couldn’t read its machines"
              text={`${why(e())}.`}
            />
          )}
        </Show>
      }
    >
      <Show
        when={props.house.groups().length}
        fallback={
          <Bare
            {...at()}
            tag="no-machines"
            icon="server"
            title="No worker in here"
            text="It has no memory to fill. A group shows here once a deploy has a worker."
          />
        }
      >
        {props.children}
      </Show>
    </Show>
  )
}
type Element = Parameters<typeof Column>[0]['children']

function Building(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue> }) {
  const place = usePlaceOf(props.world, props.env, props.hue, { hours: HOURS }, () => false)
  // The rooms are shown as they are now, also while something fails.
  untrack(() => place.setAt(null))
  const house = useHouse(place)
  const [group, setGroup] = createSignal<string | null>(null)
  const [worker, setWorker] = createSignal<string | null>(null)
  const phone = () => room() === 'phone'
  const lines = useRead<readonly LogLine[]>(() => (worker() ? talkAsk(house) : null))
  const talks = createMemo(() => (worker() ? talksOf(lines().value ?? [], worker() as string) : []))
  // A worker that left with a deploy isn't open any more.
  createEffect(() => {
    if (worker() && house.machines().value && !house.groups().some((g) => g.workers.includes(worker() as string)))
      setWorker(null)
  })
  const shown = createMemo(() => house.groups().find((g) => g.name === group()) ?? house.first())
  const running = () => house.machines().value?.running !== false
  const pick = (w: string) => {
    if (house.groups().some((g) => g.workers.includes(w))) setWorker((on) => (on === w ? null : w))
  }
  const Whole = () => (
    <Scroll weight={1} gap={16} padding={phone() ? [10, 16, 24, 16] : [14, 16, 24, 16]} testTag="house">
      <HouseTitle house={house} big={phone() ? 28 : 26} />
      <Show when={running()} fallback={<Steps place={place} small={!phone()} />}>
        <Sky house={house} height={phone() ? 84 : 110} />
      </Show>
      <Rooms
        house={house}
        group={phone() || worker() ? null : (shown()?.name ?? null)}
        worker={worker()}
        talks={talks()}
        by={phone() ? 1 : 1.3}
        onGroup={(name) => {
          setWorker(null)
          if (phone()) void iii.nav.push('machine', { id: props.env().id, group: name })
          else setGroup(name)
        }}
        onWorker={pick}
      />
      <Show when={low()}>
        <Foot />
      </Show>
      <Cellar
        house={house}
        onStore={(s) => void iii.nav.push(phone() ? 'store' : 'data', { id: props.env().id, store: s.id })}
      />
      <Show when={running()}>
        <SpeedButton place={place} />
      </Show>
      <Small testTag="house-hint">
        {!running()
          ? 'What it keeps stays. Its rooms are empty until it starts.'
          : `Press a worker to see who it talks to.${place.bars().asOf === null ? '' : ' Press the day to see the rooms then.'}`}
      </Small>
    </Scroll>
  )
  const Worker = (at: { short?: boolean }) => (
    <Show when={worker()}>
      {(w) => (
        <WorkerView
          house={house}
          worker={w()}
          lines={lines}
          talks={talks()}
          short={at.short}
          onClose={() => setWorker(null)}
          onWorker={pick}
        />
      )}
    </Show>
  )
  /** Who the worker picked talks to; else what can be done about a room. */
  const Foot = () => (
    <Show
      when={worker()}
      fallback={
        <Deeds padding={low() ? 0 : [10, 16]} testTag="foot" visible={running()}>
          <Show when={house.first()}>
            {(m) => (
              <Deed>
                <Button
                  testTag="sizes"
                  kind="outline"
                  weight={share()}
                  onPress={() => void iii.nav.push('machine', { id: props.env().id, group: m().name })}
                >
                  {house.used(m())?.falls.length ? 'More memory' : 'Look at the sizes'}
                </Button>
              </Deed>
            )}
          </Show>
          <Show when={place.state() === 'failing'}>
            <BackButton env={props.env()} deployments={place.deployments().value} fill />
          </Show>
        </Deeds>
      }
    >
      <Column padding={low() ? 0 : [12, 16]}>
        <Worker short />
      </Column>
    </Show>
  )
  return (
    <Read house={house}>
      <Show
        when={!phone()}
        fallback={
          <Column weight={1}>
            <Whole />
            <Show when={!low()}>
              <Divider visible={running() || !!worker()} />
              <Foot />
            </Show>
          </Column>
        }
      >
        <Row weight={1} align="stretch">
          <Column weight={1}>
            <Whole />
          </Column>
          <Divider vertical />
          <Column
            width={room() === 'desk' ? PANEL : undefined}
            weight={room() === 'desk' ? undefined : 1}
            testTag="beside"
          >
            <Scroll weight={1} padding={16}>
              <Show
                when={worker()}
                fallback={<Show when={shown()}>{(m) => <RoomView house={house} m={m} tall={150} />}</Show>}
              >
                <Worker />
              </Show>
            </Scroll>
          </Column>
        </Row>
      </Show>
    </Read>
  )
}

/** One room by itself, on a phone. */
export function MachinePage(props: { params: JsonObject }) {
  const id = String(props.params.id ?? '')
  const world = useWorld(() => [id])
  return (
    <EnvFrame testTag="machine" world={world} id={id} tree={false} alone>
      {(e, hue) => <One world={world} env={e} hue={hue} group={String(props.params.group ?? '')} />}
    </EnvFrame>
  )
}
function One(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; group: string }) {
  const place = usePlaceOf(props.world, props.env, props.hue, { hours: HOURS }, () => false)
  // The rooms are shown as they are now, also while something fails.
  untrack(() => place.setAt(null))
  const house = useHouse(place)
  const [group, setGroup] = createSignal(props.group)
  const m = createMemo(() => house.groups().find((g) => g.name === group()) ?? house.first())
  const titles = () => house.groups().map((g) => g.title)
  return (
    <Read house={house}>
      <Scroll weight={1} gap={16} padding={[10, 16, 24, 16]}>
        <Row>
          <EnvTag env={props.env()} />
        </Row>
        <Show when={titles().length > 1}>
          <Choice
            testTag="groups"
            compact
            light
            options={titles()}
            selected={house.groups().findIndex((g) => g.name === m()?.name)}
            onSelect={(i) => setGroup(house.groups()[i]?.name ?? '')}
          />
        </Show>
        <Show when={m()}>{(g) => <RoomView house={house} m={g} tall={190} />}</Show>
      </Scroll>
    </Read>
  )
}
