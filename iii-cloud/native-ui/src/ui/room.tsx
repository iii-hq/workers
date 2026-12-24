/**
 * One room of the building, and one worker in it: what it used, what another
 * size would have done, who it talks to, and what a person can change. What
 * changes production is held, and says what happens to what serves.
 */

import {
  type Accessor,
  Button,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  Icon,
  IconButton,
  iii,
  ListRow,
  Row,
  Show,
  Slider,
  Spinner,
  Text,
} from '@iii-dev/native-ui'
import { isBusy, waitsFor } from '../actions'
import { ENGINE, machinesKey, mayChange, moveWorker, resize, restart, restartKey } from '../actions-inside'
import { iso, memoryOfSize } from '../model/api'
import { page } from '../model/logs-feed'
import type { LogLine } from '../model/logs-lines'
import {
  cpuText,
  fallsText,
  groupTitle,
  growthOf,
  isPast,
  lastSaid,
  type Machine,
  type Machines,
  moveText,
  resizeText,
  restartText,
  sizeText,
  type Talk,
  whoIn,
  wouldText,
} from '../model/machines'
import { shortName } from '../model/text'
import { and, bytes, grouped, MINUTE, many, notFromHere, why } from '../model/words'
import { type Ask, answerOf, FN, type Kept, useWait } from '../store'
import { HoldOr } from './give'
import { HandButton } from './hand'
import { type House, stateOf, WorkerMark } from './house'
import { DayAxis, getsOf, Memory, problemOf } from './moment'
import { Figure, Heading, Small, TONE } from './parts'

const mayTouch = (h: House): boolean => h.place.world.can(FN.write) && mayChange(h.place.world, h.place.env())
/** Stopped: iii cloud restarts nothing then, and doesn't say what a size would do. */
const isStopped = (h: House): boolean => h.machines().value?.running === false
const Cant = (props: { house: House }) => (
  <Small testTag="cant-change" visible={!mayTouch(props.house)}>
    {props.house.place.world.can(FN.write)
      ? `Only an owner or an admin changes ${props.house.place.env().name}’s machines. Ask an owner of the team.`
      : notFromHere('It can’t be changed')}
  </Small>
)
/** Starts it again, or the engine, held. */
function Restart(props: { house: House; m: Machine }) {
  const env = () => props.house.place.env()
  const who = () => (props.m.own ? ENGINE : props.m.name)
  return (
    <Show when={mayTouch(props.house) && !isStopped(props.house) && !props.m.later && props.m.name !== 'iii-cron'}>
      <HoldOr
        testTag="restart"
        env={env()}
        text={`Restart ${props.m.own ? ENGINE : whoIn(props.m)}`}
        enabled={iii.env.online}
        loading={isBusy(restartKey(env(), [who()]))}
        looking={waitsFor(restartKey(env(), [who()]))}
        what={[env(), [who()]]}
        send={restart}
      />
    </Show>
  )
}

/** A group: its hours, as they were and as they would be with another size. */
export function RoomView(props: { house: House; m: Accessor<Machine>; tall: number }) {
  const h = () => props.house
  const p = () => h().place
  const m = () => props.m()
  const used = createMemo(() => h().used(m()))
  const sizes = () => h().machines().value?.sizes ?? []
  const [chosen, choose] = createSignal<string | null>(null)
  // Another room, or the size it was given meanwhile.
  createEffect(() => {
    m().name
    m().size
    choose(null)
  })
  const size = () => chosen() ?? m().size
  const other = () => size() !== m().size
  const can = () => mayTouch(h()) && !m().own && !isStopped(h()) && sizes().includes(m().size)
  const busy = () => isBusy(machinesKey(p().env())) || !!waitsFor(machinesKey(p().env()))
  const growth = () => {
    const u = used()
    return u && growthOf(u)
  }
  const cpu = createMemo(() => {
    const of = p()
      .usage()
      .value?.groups.find((g) => g.name === m().name)
      ?.points.filter((x) => x.cpu !== null && x.at >= p().span().from)
    return of?.length ? Math.max(...of.map((x) => x.cpu ?? 0)) / 1000 : null
  })
  const since = () => fallsText(used(), p().vitals().value, m(), p().deployments().value ?? [])
  /** It filled up, and doesn't any more: there is nothing to do about it. */
  const past = () => {
    const u = used()
    return !!u && isPast(u)
  }
  const seen = () => h().machines().value
  /** What another size would do is told by what it used. */
  const waits = useWait(() => other() && answerOf(p().usage()) === undefined && m().name)
  const would = () => {
    const u = used()
    return u && wouldText(u, size())
  }
  const whenText = () => resizeText(p().env().current?.number ?? null)
  return (
    <Column gap={14} testTag="room-view">
      <Column gap={4}>
        <Small testTag="room-name">{`${m().title}, with ${and(m().workers)}`}</Small>
        <Text role="title" size={26} maxLines={2} testTag="room-title">
          {groupTitle(m(), used())}
        </Text>
        <Small visible={!!since()} testTag="room-since">
          {since() ?? ''}
        </Small>
      </Column>
      <Show when={m().waits || m().change}>
        <Row gap={8} align="center" testTag="room-change">
          <Show
            when={m().change?.state !== 'failed'}
            fallback={<Icon name="circle-alert" tone="danger" a11yLabel="failed" />}
          >
            <Spinner size={14} />
          </Show>
          <Text role="small" weight={1} tone={m().change?.state === 'failed' ? 'danger' : 'default'}>
            {m().waits
              ? 'No machine has room for it yet. It starts by itself when one has, mostly within minutes.'
              : m().change?.state === 'failed'
                ? `It didn’t take ${sizeText(m().change?.to ?? '')}, and goes on with ${m().limit ? bytes(m().limit ?? 0) : 'what it had'}.`
                : `It takes ${sizeText(m().change?.to ?? '')} now`}
          </Text>
        </Row>
      </Show>
      <Show when={used()?.readings.some((r) => r !== null)}>
        <Column gap={4}>
          <Memory
            usage={p().usage().value}
            vitals={p().vitals().value}
            span={p().span()}
            at={p().at()}
            group={{ ...m(), limit: other() ? memoryOfSize(size()) : m().limit }}
            height={props.tall}
          />
          <DayAxis place={p()} />
        </Column>
      </Show>
      <Show when={can()}>
        <Column gap={10}>
          <Slider
            testTag="size"
            a11yLabel={`The memory of ${m().title}`}
            value={sizes().indexOf(size())}
            min={0}
            max={sizes().length - 1}
            step={1}
            marks={[sizes().indexOf(m().size)]}
            label={`${sizeText(size())}, ${cpuText(size())}`}
            enabled={!busy()}
            onChange={(i) => choose(sizes()[i] ?? null)}
          />
          <Text role="small" testTag="would" visible={!other() || !!would() || !p().usage().value}>
            {!other()
              ? 'Slide to see these hours with another size.'
              : (would() ?? (waits() ? 'Reading what it used…' : 'Couldn’t read what it used, nor if this is enough.'))}
          </Text>
          <Small visible={other()} testTag="what-then">
            {other() ? whenText() : ''}
          </Small>
        </Column>
      </Show>
      <Row gap={16} align="start" testTag="room-figures">
        <Show when={growth()}>{(g) => <Figure value={bytes(g() * 1)} label="more every minute" />}</Show>
        <Show when={memoryOfSize(m().size)}>
          <Figure
            value={cpuText(m().size)}
            label={cpu() === null ? 'at most' : `the most it used is ${Math.round((cpu() ?? 0) * 100) / 100}`}
          />
        </Show>
      </Row>
      <Show when={m().own}>
        <Small testTag="room-own">There is nothing to set here: iii cloud gives it what it needs.</Small>
      </Show>
      <Cant house={h()} />
      <Small testTag="room-stopped" visible={mayTouch(h()) && !m().own && isStopped(h())}>
        It is stopped. Once it runs again you can restart it here, or give it another size.
      </Small>
      <Row gap={8} wrap testTag="room-does">
        <Show
          when={other() && seen()}
          fallback={
            <>
              <Show when={!past()}>
                <Restart house={h()} m={m()} />
              </Show>
              <Show when={used()?.falls.length && !past() && p().env().current}>
                <HandButton
                  env={p().env()}
                  world={p().world}
                  kind="primary"
                  label="Fix what grows"
                  problem={() => problemOf(p())}
                  gets={() => getsOf(p())}
                />
              </Show>
            </>
          }
        >
          {(all) => (
            <>
              <Button testTag="keep" kind="outline" onPress={() => choose(null)}>
                {`Keep ${sizeText(m().size)}`}
              </Button>
              <HoldOr
                testTag="resize"
                env={p().env()}
                primary
                text={`Give it ${sizeText(size())}`}
                loading={busy()}
                enabled={iii.env.online && !waits()}
                what={[p().env(), all(), m(), size()]}
                send={resize}
              />
            </>
          )}
        </Show>
      </Row>
      <Small
        visible={!other() && !past() && mayTouch(h()) && !isStopped(h()) && m().name !== 'iii-cron' && !m().later}
        testTag="restart-does"
      >
        {restartText(m())}
      </Small>
    </Column>
  )
}

/** The last quarter of an hour of the log, once for every worker of it. */
/** The lines of a quarter of an hour, or the newest of them. */
export interface Talked {
  lines: readonly LogLine[]
  cut: boolean
}
export const talkAsk = (h: House): Ask<Talked> => {
  const [e, moment] = [h.place.env(), h.place.moment()]
  return {
    key: `talk ${e.id} ${moment.from}`,
    every: MINUTE,
    run: async () => {
      const got = await page(e, { since: iso(moment.from), until: iso(moment.to) })
      return { lines: got.lines, cut: got.cursor !== null }
    },
  }
}

/** A worker: how it is, who it talks to, what it said, and where it is. */
export function WorkerView(props: {
  house: House
  worker: string
  lines: Accessor<Kept<Talked>>
  talks: readonly Talk[]
  /** Where there is little room: what it said once. */
  short?: boolean
  onClose?: () => void
  onWorker: (worker: string) => void
}) {
  const h = () => props.house
  const p = () => h().place
  const m = createMemo(
    () =>
      h()
        .groups()
        .find((g) => g.workers.includes(props.worker)) ?? null,
  )
  const v = () => stateOf(h(), props.worker)
  const said = createMemo(() => lastSaid(props.lines().value?.lines ?? [], props.worker, props.short ? 1 : 3))
  const beside = () => (m()?.workers ?? []).filter((w) => w !== props.worker)
  const [to, moveTo] = createSignal<string | null>(null)
  createEffect(() => {
    props.worker
    moveTo(null)
  })
  const rooms = () =>
    h()
      .groups()
      .filter((g) => !g.own)
  const target = () => rooms().find((g) => g.name === to() && g.name !== m()?.name)
  const movable = () => mayTouch(h()) && !m()?.own && rooms().length > 1 && !!h().machines().value
  return (
    <Column gap={props.short ? 10 : 18} testTag="worker-view">
      <Column gap={4}>
        <Row gap={8} align="center">
          <WorkerMark house={h()} worker={props.worker} />
          <Text role="title" size={props.short ? 20 : 24} maxLines={1} weight={1} testTag="worker-name">
            {props.worker}
          </Text>
          <Show when={props.onClose}>
            <IconButton testTag="close" icon="x" label="Close" onPress={() => props.onClose?.()} />
          </Show>
        </Row>
        <Small testTag="worker-is">
          {[
            `in ${m()?.title ?? 'no group'}, ${beside().length ? `with ${and(beside())}` : 'alone'}`,
            v() ? (v()?.restarts ? many(v()?.restarts ?? 0, 'restart') : v()?.ready ? 'ready' : 'not ready') : null,
          ]
            .filter((x) => x)
            .join('. ')}
        </Small>
      </Column>
      <Column gap={4} testTag="talks">
        <Heading title="TALKS TO" />
        <For each={props.talks.slice(0, props.short ? 3 : 8)}>
          {(t) => (
            <Show
              when={!props.short}
              fallback={
                <Row gap={8}>
                  <Text role="small" weight={1} maxLines={1}>
                    {t.who}
                  </Text>
                  <Small tone={t.failed ? 'danger' : 'muted'}>{talkText(t)}</Small>
                </Row>
              }
            >
              <ListRow
                testTag={`talk:${t.who}`}
                title={t.who}
                subtitle={talkText(t)}
                subtitleTone={t.failed ? 'danger' : 'muted'}
                onPress={() => props.onWorker(t.who)}
              />
            </Show>
          )}
        </For>
        <Small visible={!props.talks.length} testTag="no-talks">
          {props.lines().error
            ? `Couldn’t read the log: ${why(props.lines().error)}`
            : props.lines().value
              ? `Nobody wrote in the log for the same request as it, in ${props.lines().value?.cut ? 'the newest lines of this quarter' : 'this quarter'} of an hour`
              : 'Reading the log…'}
        </Small>
      </Column>
      <Show when={said().length}>
        <Column gap={6} testTag="said">
          <Heading title="IT SAID" />
          <For each={said()}>
            {(l) => (
              <Text
                role="codeSmall"
                tone={l.level === 'info' || l.level === 'debug' ? 'default' : TONE[l.level]}
                maxLines={2}
              >
                {l.text}
              </Text>
            )}
          </For>
        </Column>
      </Show>
      <Show when={movable()}>
        <Column gap={8} testTag="move">
          <Heading title="WHERE IT IS" />
          <Row gap={8} wrap>
            <For each={rooms()}>
              {(g) => (
                <Chip
                  testTag={`move:${g.name}`}
                  text={shortName(g.title)}
                  selected={g.name === (to() ?? m()?.name)}
                  onPress={() => moveTo(g.name)}
                />
              )}
            </For>
          </Row>
          <Show when={target()}>
            {(g) => (
              <>
                <Small testTag="move-does">{moveText(props.worker, m(), g())}</Small>
                <Row>
                  <HoldOr
                    testTag="move-it"
                    env={p().env()}
                    primary
                    text={`Move it to ${shortName(g().title)}`}
                    loading={isBusy(machinesKey(p().env()))}
                    looking={waitsFor(machinesKey(p().env()))}
                    enabled={iii.env.online}
                    what={[p().env(), h().machines().value as Machines, props.worker, g()]}
                    send={moveWorker}
                    onSent={(ok) => ok && moveTo(null)}
                  />
                </Row>
              </>
            )}
          </Show>
        </Column>
      </Show>
      <Row gap={8} wrap>
        <Button
          testTag="worker-log"
          kind="outline"
          onPress={() =>
            void iii.nav.push('logs', {
              id: p().env().id,
              worker: props.worker,
              view: 'lines',
              ...(p().at() === null ? {} : { from: p().moment().from, to: p().moment().to }),
            })
          }
        >
          Its log
        </Button>
        <Show when={m()?.own === false}>
          <Button
            testTag="worker-told"
            kind="outline"
            onPress={() => void iii.nav.push('config', { id: p().env().id })}
          >
            What it is told
          </Button>
        </Show>
        <Show when={m()}>{(g) => <Restart house={h()} m={g()} />}</Show>
      </Row>
    </Column>
  )
}
const talkText = (t: Talk): string => `${many(t.requests, 'request')}${t.failed ? `, ${grouped(t.failed)} failed` : ''}`
