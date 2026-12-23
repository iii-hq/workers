/** The versions of one environment: how often one goes live, how long each took and served, and one of them in full. */

import {
  type Accessor,
  Button,
  Chip,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  type Hue,
  IconButton,
  Match,
  Row,
  Scroll,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { pullRequest } from '../actions'
import type { Env } from '../model/api'
import { clock, pageOf, servedFor, type Turn } from '../model/deploys'
import { backTo, between, inTheWay, type Ready, readyOf } from '../model/versions'
import { grouped, lasting, many, why } from '../model/words'
import { commitsAsk, now, useRead, type World } from '../store'
import { room, Whose } from '../ui/parts'
import { Turns, topOf, WEEKS, Week, weeksFrom } from '../ui/turns'
import { WayUp } from '../ui/up'
import { type History, openBack, openDeploy, useHistory, VersionDetail } from '../ui/version'

const MOST = { phone: 12, fold: 22, desk: 30 } as const

/** `3 of 14 failed in 30 days, fixed in 5 h 21 min. Usually live in 3:59.` */
export function rhythm(h: Pick<History, 'stats'>): string | null {
  const s = h.stats()
  const all = s ? s.live + s.failed : 0
  if (!s || !all) return null
  const failed = s.failed
    ? `${grouped(s.failed)} of ${many(all, 'version')} failed in 30 days${s.fixedIn ? `, fixed in ${lasting(s.fixedIn)}` : ''}.`
    : `${many(all, 'version')} in 30 days, none failed.`
  return s.usual ? `${failed} Usually live in ${clock(s.usual)}.` : failed
}

/** The biggest line: what serves, and since when. */
function titleNow(h: History, now: number): string {
  const live = h.turns().find((t) => t.went === 'live')
  const served = live && servedFor(live, now)
  return live && served !== null && served !== undefined
    ? `#${live.d.number} live for ${lasting(served)}`
    : 'Nothing went live here yet'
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
      <Whose env={props.env()} hue={props.hue()} strong />
      <Text role="title" size={room() === 'phone' ? 28 : 26} maxLines={3} testTag="deploys-title">
        {titleNow(h, now())}
      </Text>
      <Text role="small" tone="muted" maxLines={3} visible={!!rhythm(h)} testTag="rhythm">
        {rhythm(h) ?? ''}
      </Text>
      <Text role="small" tone="warning" maxLines={2} visible={!!h.kept().error} testTag="deploys-old">
        {h.kept().error
          ? `Couldn’t read the versions: ${why(h.kept().error)}${h.all().length ? '. These are from before' : ''}`
          : ''}
      </Text>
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
              <Text tone="muted" testTag="no-versions" visible={h.kept().error === null}>
                {props.env().branch
                  ? `Push to ${props.env().branch}, and its first version goes up here.`
                  : 'Its first version shows here when it goes up.'}
              </Text>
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
                <Divider />
                <Show when={turn()?.d.id} keyed>
                  {(_id: string) => (
                    <Show when={turn()}>{(t) => <VersionDetail history={h} turn={t()} most={4} />}</Show>
                  )}
                </Show>
              </Column>
            </Scroll>
            <Show when={turn()}>
              {(t) => (
                <>
                  <Divider />
                  <Column padding={[12, 16]}>
                    <Next history={h} turn={t()} />
                  </Column>
                </>
              )}
            </Show>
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
          <Show when={turn()}>
            {(t) => (
              <>
                <Divider />
                <Column padding={16}>
                  <Next history={h} turn={t()} small />
                </Column>
              </>
            )}
          </Show>
        </Column>
      </Show>
    </Show>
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
  return (
    <Column gap={8}>
      <Turns
        turns={page().items}
        usual={props.usual}
        now={now()}
        hue={props.hue}
        selected={props.selected?.d.id ?? null}
        onSelect={props.onSelect}
        height={room() === 'phone' ? 150 : 170}
      />
      <Row align="center" justify="spaceBetween" visible={page().older || back() > 0}>
        <IconButton
          testTag="older"
          icon="chevron-left"
          label="Older versions"
          enabled={page().older}
          onPress={() => setBack((n) => n + 1)}
        />
        <IconButton
          testTag="newer"
          icon="chevron-right"
          label="Newer versions"
          enabled={back() > 0}
          onPress={() => setBack((n) => Math.max(0, n - 1))}
        />
      </Row>
    </Column>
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
  return (
    <Column gap={20} testTag="weeks">
      <For each={from()}>
        {(at, i) => (
          <Week
            from={at}
            now={now()}
            turns={props.turns}
            bars={i() === WEEKS - 1 ? h().week() : null}
            usual={props.usual}
            top={top()}
            hue={props.hue}
            selected={props.selected?.d.id ?? null}
            onSelect={props.onSelect}
            height={i() === WEEKS - 1 ? 148 : 112}
          />
        )}
      </For>
      <Text role="small" tone="muted" maxLines={2}>
        {`The taller, the longer it took to go live. A red one never did.${h().week() ? ' The bars under the last week are its requests.' : ''}`}
      </Text>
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

/** What a person can do about the version they look at. */
function Next(props: { history: History; turn: Turn; small?: boolean }) {
  const h = () => props.history
  const env = () => h().env()
  const d = () => props.turn.d
  const ready = useReady(h().world, env)
  const commits = useRead(() => (ready() ? commitsAsk((ready() as Ready).from) : null))
  const waiting = () => {
    const r = ready()
    const b = r && between(commits().value ?? [], r.from.current?.sha ?? null, r.to.current?.sha ?? null)
    return b?.commits.length ?? 0
  }
  const canBack = () => backTo(h().all()).some((x) => x.id === d().id)
  const blocked = () => inTheWay(h().all())
  return (
    <Column gap={6} testTag="next">
      <Row gap={8} align="start">
        <Choose>
          <Match when={props.turn.went === 'coming'}>
            <Button
              testTag="see-going"
              kind="primary"
              weight={1}
              small={props.small}
              onPress={() => openDeploy(env(), d().id)}
            >
              {d().status === 'needs_action' ? `See what #${d().number} waits for` : `See #${d().number} go live`}
            </Button>
          </Match>
          <Match when={props.turn.went === 'failed' || props.turn.went === 'never'}>
            <Button
              testTag="see-why"
              kind="primary"
              weight={1}
              small={props.small}
              onPress={() => openDeploy(env(), d().id)}
            >
              {props.turn.went === 'failed' ? `See why #${d().number} failed` : `See how far #${d().number} came`}
            </Button>
          </Match>
          <Match when={canBack() && env().status === 'active'}>
            <Show
              when={!blocked()}
              fallback={
                <Text role="small" tone="muted" weight={1} maxLines={2} testTag="blocked">
                  {`#${blocked()?.number} is on its way or waits: going back can come after it`}
                </Text>
              }
            >
              <Button
                testTag="go-back"
                kind="outline"
                icon="undo-2"
                weight={1}
                small={props.small}
                onPress={() => openBack(env(), d().id)}
              >
                {`Go back to #${d().number}`}
              </Button>
            </Show>
          </Match>
          <Match when={props.turn.went === 'live' && ready()}>
            {(r) => (
              <WayUp
                ready={r()}
                commits={commits().value}
                world={h().world}
                testTag="bring"
                small={props.small}
                label={`Bring ${waiting() ? many(waiting(), 'commit') : 'what is new'} from ${r().from.name}`}
                told
                weight={1}
              />
            )}
          </Match>
          <Match when={props.turn.went === 'live' || props.turn.went === 'past'}>
            <Button
              testTag="see-how"
              kind="outline"
              weight={1}
              small={props.small}
              onPress={() => openDeploy(env(), d().id)}
            >
              {`See how #${d().number} went up`}
            </Button>
          </Match>
        </Choose>
      </Row>
    </Column>
  )
}
