/** The versions of one environment: how often one goes live, how long each took and served, and one of them in full. */

import {
  type Accessor,
  Button,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  For,
  type Hue,
  IconButton,
  Match,
  onCleanup,
  Row,
  Scroll,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { pullRequest } from '../actions'
import type { Deployment, Env } from '../model/api'
import { clock, pageOf, type Turn, type Way } from '../model/deploys'
import { backTo, inTheWay, isGoing, type Ready, readyOf } from '../model/versions'
import { firstComes, grouped, lasting, many, titleOf, why } from '../model/words'
import { againEnv, FN, now, useCrossings, type World } from '../store'
import { wayFrom } from '../ui/need'
import { Dated, How, low, room, Small } from '../ui/parts'
import { Release } from '../ui/release'
import { Turns, topOf, WEEKS, Week, weeksFrom } from '../ui/turns'
import { WayUp } from '../ui/up'
import { type History, openBack, openDeploy, useHistory, VersionDetail } from '../ui/version'

/** So many numbers and dots are drawn in one step. */
const AT_ONCE = 8
const MOST = { phone: 12, fold: 22, desk: 30 } as const

/** `3 of 14 failed in 30 days, another live in 5 h 21 min. Usually live in 3:59.` */
export function rhythm(h: Pick<History, 'stats'>): string | null {
  const s = h.stats()
  const all = s ? s.live + s.failed : 0
  if (!s || !all) return null
  const failed = s.failed
    ? `${grouped(s.failed)} of ${many(all, 'version')} failed in 30 days${s.fixedIn ? `, another live in ${lasting(s.fixedIn)}` : ''}.`
    : `${many(all, 'version')} in 30 days, none failed.`
  return s.usual ? `${failed} Usually live in ${clock(s.usual)}.` : failed
}

/** The biggest line: what serves, and since when. When the list can't be read, the project's own word for it. */
function titleNow(h: History, now: number): string {
  const live = h.turns().find((t) => t.went === 'live')
  const d = live?.d ?? h.env().current
  const since = live?.from ?? d?.finishedAt
  if (d) return since ? `#${d.number} live for ${lasting(Math.max(0, now - since))}` : `#${d.number} is live`
  return h.kept().value === null ? 'Its versions can’t be read now' : 'Nothing went live here yet'
}

export function Deploys(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; selected?: string | null }) {
  const h = useHistory(props.world, props.env)
  const [chosen, choose] = createSignal<string | null>(props.selected ?? null)
  const [who, setWho] = createSignal<string | null>(null)
  const turns = createMemo(() => h.turns().filter((t) => !who() || h.who(t.d) === who()))
  const turn = createMemo(
    () => turns().find((t) => t.d.id === chosen()) ?? turns().find((t) => t.went === 'live') ?? turns()[0] ?? null,
  )
  const usual = () => h.stats()?.usual ?? null
  const Head = () => (
    <Column gap={8} testTag="deploys-head">
      <How env={props.env()} hue={props.hue()} world={props.world} />
      <Text role="title" size={room() === 'phone' ? 28 : 26} maxLines={3} testTag="deploys-title">
        {titleNow(h, now())}
      </Text>
      <Small maxLines={3} visible={!!rhythm(h)} testTag="rhythm">
        {rhythm(h) ?? ''}
      </Small>
      <Show when={h.kept().error}>
        {(e) => (
          <Row gap={12} align="center">
            <Text role="small" tone="warning" weight={1} maxLines={3} testTag="deploys-old">
              {`Couldn’t read the versions: ${why(e())}${h.all().length ? '. These are from before' : ''}`}
            </Text>
            <Button testTag="read-again" small kind="outline" onPress={() => againEnv(props.env().id)}>
              Try again
            </Button>
          </Row>
        )}
      </Show>
    </Column>
  )
  return (
    <Show
      when={h.all().length}
      fallback={
        <Scroll weight={1} testTag="deploys">
          <Column gap={12} padding={room() === 'phone' ? [16, 16] : [20, 24]}>
            <Show when={h.kept().value !== null || h.kept().error !== null}>
              <Head />
              <Show
                when={h.kept().error}
                fallback={
                  <Text tone="muted" testTag="no-versions">
                    {firstComes(props.env().branch)}
                  </Text>
                }
              >
                <Known env={props.env()} />
              </Show>
            </Show>
          </Column>
        </Scroll>
      }
    >
      <Show
        when={room() === 'desk'}
        fallback={
          <Column weight={1} testTag="deploys">
            <Scroll weight={1}>
              <Column gap={20} padding={[16, 16, 24, 16]}>
                <Head />
                <Newest turns={turns()} usual={usual()} hue={props.hue()} selected={turn()} onSelect={choose} />
                <Show when={low() && turn()}>{(t) => <Next history={h} turn={t()} inside />}</Show>
                <Divider />
                <Show when={turn()?.d.id} keyed>
                  {(_id: string) => (
                    <Show when={turn()}>{(t) => <VersionDetail history={h} turn={t()} most={4} />}</Show>
                  )}
                </Show>
              </Column>
            </Scroll>
            <Show when={!low() && turn()}>{(t) => <Next history={h} turn={t()} />}</Show>
          </Column>
        }
      >
        <Column weight={1} testTag="deploys">
          <Scroll weight={1}>
            <Column gap={24} padding={[20, 24]}>
              <Row gap={16} align="start">
                <Column weight={1}>
                  <Head />
                </Column>
                <Show when={h.people().length > 1}>
                  <Row gap={6} testTag="people">
                    <Chip testTag="by:all" text="All" selected={who() === null} onPress={() => setWho(null)} />
                    <For each={h.people().slice(0, 5)}>
                      {(name) => (
                        <Chip
                          testTag={`by:${name}`}
                          text={name}
                          selected={who() === name}
                          onPress={() => setWho(who() === name ? null : name)}
                        />
                      )}
                    </For>
                  </Row>
                </Show>
              </Row>
              <Weeks
                history={h}
                turns={turns()}
                hue={props.hue()}
                selected={turn()}
                onSelect={choose}
                usual={usual()}
              />
            </Column>
          </Scroll>
        </Column>
        <Divider vertical />
        <Column width={348} testTag="panel">
          <Scroll weight={1}>
            <Column padding={20}>
              <Show when={turn()?.d.id} keyed>
                {(_id: string) => <Show when={turn()}>{(t) => <VersionDetail history={h} turn={t()} />}</Show>}
              </Show>
            </Column>
          </Scroll>
          <Show when={turn()}>{(t) => <Next history={h} turn={t()} small />}</Show>
        </Column>
      </Show>
    </Show>
  )
}

/** Without the list, what the project itself says of its versions: the one that serves and the newest. */
function Known(props: { env: Env }) {
  const all = () => [props.env.latest, props.env.current].filter((d): d is Deployment => d !== null)
  return (
    <Column gap={12} testTag="known">
      <For each={all()}>
        {(d) => (
          <Row gap={12} align="center" testTag={`known:${d.number}`}>
            <Release
              size="large"
              state={
                d.current
                  ? 'live'
                  : isGoing(d) || d.status === 'needs_action'
                    ? 'coming'
                    : d.status === 'failed'
                      ? 'failed'
                      : 'missing'
              }
            />
            <Column weight={1} gap={2}>
              <Text maxLines={2} onPress={() => openDeploy(props.env, d.id)}>
                {`#${d.number}, ${titleOf(d)}`}
              </Text>
              <Dated
                words={d.current ? 'Serves since' : isGoing(d) ? 'On its way since' : 'Newest, from'}
                at={d.finishedAt ?? d.createdAt}
              />
            </Column>
          </Row>
        )}
      </For>
    </Column>
  )
}

/** The newest ones side by side; an older page is one tap away. */
function Newest(props: {
  turns: readonly Turn[]
  usual: number | null
  hue: Hue
  selected: Turn | null
  onSelect: (id: string) => void
}) {
  const [back, setBack] = createSignal(0)
  const page = createMemo(() => pageOf(props.turns, MOST[room()], back()))
  const more = () => page().older || back() > 0
  const Step = (step: { by: 1 | -1 }) => (
    <Show when={more()}>
      <IconButton
        testTag={step.by > 0 ? 'older' : 'newer'}
        icon={step.by > 0 ? 'chevron-left' : 'chevron-right'}
        label={step.by > 0 ? 'Older versions' : 'Newer versions'}
        enabled={step.by > 0 ? page().older : back() > 0}
        onPress={() => setBack((n) => Math.max(0, n + step.by))}
      />
    </Show>
  )
  return (
    <Turns
      turns={page().items}
      usual={props.usual}
      now={now()}
      hue={props.hue}
      selected={props.selected?.d.id ?? null}
      onSelect={props.onSelect}
      height={room() === 'phone' ? 150 : 170}
      older={<Step by={1} />}
      newer={<Step by={-1} />}
    />
  )
}

/** On a desk, four weeks one under the other: when each went up, over the requests that are still counted. */
function Weeks(props: {
  history: History
  turns: readonly Turn[]
  usual: number | null
  hue: Hue
  selected: Turn | null
  onSelect: (id: string) => void
}) {
  const h = () => props.history
  const from = createMemo(() => weeksFrom(h().week(), now()))
  const top = createMemo(() => topOf(props.turns, props.usual))
  // The newest come with the page, and the others in the steps after it: all in one would be its longest.
  const [so, setSo] = createSignal(AT_ONCE)
  createEffect(() => {
    if (so() >= props.turns.length) return
    const soon = setTimeout(() => setSo((n) => n + AT_ONCE), 0)
    onCleanup(() => clearTimeout(soon))
  })
  const drawn = createMemo(() => new Set(props.turns.slice(0, so()).map((t) => t.d.id)))
  return (
    <Column gap={20} testTag="weeks">
      {/* By their places: when the oldest hour counted moves on, no week is drawn again. */}
      <For each={from().map((_, i) => i)}>
        {(i) => (
          <Week
            from={from()[i]}
            now={now()}
            turns={props.turns}
            bars={i === WEEKS - 1 ? h().week() : null}
            usual={props.usual}
            top={top()}
            hue={props.hue}
            selected={props.selected?.d.id ?? null}
            onSelect={props.onSelect}
            height={i === WEEKS - 1 ? 148 : 112}
            drawn={drawn()}
          />
        )}
      </For>
      <Small maxLines={2}>
        {`The taller, the longer it took to go live. A red one never did.${h().week() ? ' The bars under the last week are its requests.' : ''}`}
      </Small>
    </Column>
  )
}

/** What is waiting in the environment before production. */
function useReady(world: World, env: Accessor<Env>): Accessor<Ready | null> {
  return createMemo(() => {
    const project = env().production ? world.projects().find((p) => p.id === env().projectId) : null
    const ready = project ? readyOf(project) : null
    return ready?.to.id === env().id && pullRequest(ready) ? ready : null
  })
}

type Step =
  | { does: 'see' | 'blocked' }
  /** `to`: its number; null: any of them. */
  | { does: 'back'; to: number | null; id?: string; first: boolean }
  | { does: 'bring'; ready: Ready }
/**
 * What a person can do about the version they look at, or nothing. About the one that serves: what waits to go up
 * after it, and the way back; the way back comes first while it goes wrong.
 */
export function nextOf(
  turn: Turn,
  env: Env,
  all: readonly Deployment[],
  ready: Ready | null,
  wrong: boolean,
  canWrite: boolean,
  way: () => Way | null,
): Step | null {
  if (turn.went !== 'live' && turn.went !== 'past') return { does: 'see' }
  const on = canWrite && env.status === 'active'
  if (turn.went === 'past') {
    if (!on || !backTo(all).some((x) => x.id === turn.d.id)) return null
    return inTheWay(all) ? { does: 'blocked' } : { does: 'back', to: turn.d.number, id: turn.d.id, first: false }
  }
  const back = on ? way() : null
  if (ready && !(wrong && back)) return { does: 'bring', ready }
  // Its page has them all: one that is in doubt isn't named here.
  return back && { does: 'back', to: back.bad ? null : back.target.number, first: wrong && !back.bad }
}

/** The foot of the page: one button at most, and no foot without one. */
function Next(props: {
  history: History
  turn: Turn
  small?: boolean
  /** Among what is read, on a page too low for a foot. */
  inside?: boolean
}) {
  const h = () => props.history
  const env = () => h().env()
  const d = () => props.turn.d
  const ready = useReady(h().world, env)
  const between = useCrossings(() => (ready() ? [ready() as Ready] : []))
  const waiting = () => {
    const c = ready() && between(ready() as Ready)
    return c && !c.more ? c.waiting.length : 0
  }
  const next = createMemo(() =>
    nextOf(
      props.turn,
      env(),
      h().all(),
      ready(),
      ['failing', 'part'].includes(h().world.state(env())),
      h().world.can(FN.write),
      () => wayFrom(h().world, env(), h().all()),
    ),
  )
  const is = <K extends Step['does']>(does: K) => {
    const s = next()
    return s?.does === does ? (s as Extract<Step, { does: K }>) : null
  }
  const seeing = () => {
    const n = `#${d().number}`
    if (props.turn.went === 'failed') return `See why ${n} failed`
    if (props.turn.went === 'never') return `See how far ${n} came`
    return d().status === 'needs_action' ? `See what ${n} waits for` : `See ${n} go live`
  }
  return (
    <Show when={next()}>
      <Show when={!props.inside}>
        <Divider />
      </Show>
      <Row padding={props.inside ? 0 : props.small ? 16 : [12, 16]} testTag="next">
        <Choose>
          <Match when={is('see')}>
            <Button
              testTag={props.turn.went === 'coming' ? 'see-going' : 'see-why'}
              kind="primary"
              weight={1}
              small={props.small}
              onPress={() => openDeploy(env(), d().id)}
            >
              {seeing()}
            </Button>
          </Match>
          <Match when={is('blocked')}>
            <Small weight={1} maxLines={2} testTag="blocked">
              {`#${inTheWay(h().all())?.number} is on its way or waits: going back can come after it`}
            </Small>
          </Match>
          <Match when={is('back')}>
            {(b) => (
              <Button
                testTag="go-back"
                kind={b().first ? 'primary' : 'outline'}
                icon="undo-2"
                weight={1}
                small={props.small}
                onPress={() => openBack(env(), b().id)}
              >
                {`Go back to ${b().to === null ? 'a version' : `#${b().to}`}`}
              </Button>
            )}
          </Match>
          <Match when={is('bring')}>
            {(b) => (
              <WayUp
                ready={b().ready}
                testTag="bring"
                small={props.small}
                label={`Bring ${waiting() ? many(waiting(), 'commit') : 'what is new'} from ${b().ready.from.name}`}
                weight={1}
              />
            )}
          </Match>
        </Choose>
      </Row>
    </Show>
  )
}
