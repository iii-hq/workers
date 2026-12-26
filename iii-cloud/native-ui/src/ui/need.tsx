/** What needs the person: a card each, one sentence and the action beside it. */

import {
  Button,
  Card,
  Column,
  createMemo,
  type Hue,
  Icon,
  IconButton,
  type IconName,
  iii,
  Match,
  Row,
  Show,
  StatusDot,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { backKey, goBack, isBusy, versionKey, waitsFor } from '../actions'
import type { Hand } from '../model/agents'
import type { Deployment, Env } from '../model/api'
import { lastHours } from '../model/day'
import { type Way, wayOf, wayText } from '../model/deploys'
import type { Need } from '../model/needs'
import { reuse } from '../model/same'
import type { Crossing } from '../model/up'
import { marksIn, type Ready } from '../model/versions'
import { doing, many } from '../model/words'
import { putAway, useCanWrite, type World } from '../store'
import { Again } from './agent'
import { DayBars, Marks } from './clock'
import { openAgent } from './hand'
import { Held } from './held'
import { about, Dated, Deed, EnvTag, HoldButton, hourOf, Small, share, Until } from './parts'
import { Release, Stages } from './release'
import { WayUp } from './up'
import { openBack, openDeploy } from './version'

export const openEnv = (env: Env, at?: number | null): void =>
  void iii.nav.push('env', { id: env.id, ...(at ? { at } : {}) })

const KIND: Record<Need['kind'], { word: string; icon: IconName; tone: Tone; card: Tone }> = {
  failing: { word: 'Failing', icon: 'square', tone: 'danger', card: 'danger' },
  changed: { word: 'Just changed', icon: 'clock', tone: 'muted', card: 'default' },
  back: { word: 'Came back', icon: 'square', tone: 'danger', card: 'danger' },
  off: { word: 'Stopped', icon: 'square', tone: 'attention', card: 'attention' },
  part: { word: 'Partly up', icon: 'square', tone: 'attention', card: 'attention' },
  held: { word: 'Waits for you', icon: 'circle-dashed', tone: 'attention', card: 'attention' },
  question: { word: 'An agent asks', icon: 'message-circle-question-mark', tone: 'attention', card: 'attention' },
  failed: { word: 'Didn’t go live', icon: 'square', tone: 'danger', card: 'default' },
  ready: { word: 'Ready to go up', icon: 'arrow-big-up', tone: 'muted', card: 'default' },
}

/** `shop has 5 commits waiting in staging`, once the branches say how many. */
export function readyTitle(ready: Ready, c: Crossing | null): string {
  const n = c?.waiting.length ?? 0
  const what = !n ? 'something new' : c?.more ? `more than ${many(n, 'commit')}` : many(n, 'commit')
  return `${ready.project.name} has ${what} waiting in ${ready.from.name}`
}

/** The way back to the version before, as it is known from the list of the projects. */
export const wayFrom = (world: World, env: Env, all: readonly Deployment[] | null | undefined): Way | null =>
  wayOf(all ?? [], world.bars(env), world.known(env.id).vitals)
/**
 * The way back to the version before, held: with what it does in a line under
 * it (`backLine`). It is the likeliest thing to do only while the environment
 * fails and that version is known to have been well. Where requests failed with
 * that one too it leads to the page where the others are.
 */
export function BackButton(props: {
  env: Env
  world: World
  deployments: readonly Deployment[] | null | undefined
  small?: boolean
  /** One of the `Deeds`: takes its share of their line. */
  fill?: boolean
}) {
  const can = useCanWrite()
  const back = createMemo<Way | null>((had) =>
    reuse(had, can() ? wayFrom(props.world, props.env, props.deployments) : null),
  )
  const weight = () => (props.fill ? share() : undefined)
  const well = () => !back()?.bad && !!back()?.count?.requests && props.world.state(props.env) === 'failing'
  return (
    <Show when={back()}>
      {(b) => {
        const Back = () => (
          <Show
            when={!b().bad}
            fallback={
              <Button
                testTag={`back:${props.env.id}`}
                kind="outline"
                // In the half of a narrow pane there is room for the words alone.
                icon={weight() ? undefined : 'undo-2'}
                small={props.small}
                weight={weight()}
                onPress={() => openBack(props.env)}
              >
                Go back to a version
              </Button>
            }
          >
            <HoldButton
              testTag={`back:${props.env.id}`}
              production={props.env.production}
              kind={well() ? 'primary' : 'outline'}
              icon="undo-2"
              small={props.small}
              weight={weight()}
              brief={!!weight()}
              loading={isBusy(versionKey(props.env))}
              looking={waitsFor(backKey(props.env), versionKey(props.env))}
              // What was counted meanwhile is no other way back.
              what={[props.env, { serving: b().serving, target: b().target, served: null }]}
              send={goBack}
            >
              {`Back to #${b().target.number}`}
            </HoldButton>
          </Show>
        )
        return props.fill ? (
          <Deed>
            <Back />
          </Deed>
        ) : (
          <Back />
        )
      }}
    </Show>
  )
}
/** What is under it: what is known of that version, or what is waited for. */
export function backLine(world: World, env: Env, deployments: readonly Deployment[] | null | undefined): string | null {
  const b = wayFrom(world, env, deployments)
  const waits = waitsFor(backKey(env), versionKey(env))
  return b && (waits ?? [b.bad ? '' : 'Press and hold.', wayText(b)].filter((x) => x).join(' '))
}

/** What answers a need: the fields of a version that waits, then the actions, the likeliest first. */
export function NeedActions(props: { need: Need; world: World; small?: boolean }) {
  const waits = () => (props.need.kind === 'held' ? props.need.deployment : null)
  const actions = () => <Actions need={props.need} world={props.world} small={props.small} />
  return (
    <Show
      when={waits()}
      fallback={
        <Row gap={8} align="center" wrap>
          {actions()}
        </Row>
      }
    >
      {(d) => (
        <Held env={props.need.env} deployment={d()} world={props.world} small={props.small}>
          {actions()}
        </Held>
      )}
    </Show>
  )
}

/** What came back was looked at, and nothing is to be done: this device tells it no more, unless it is taken back. */
export const PutAway = (props: { of: Hand; testTag: string }) => {
  const away = async () => {
    const it = props.of
    putAway(it)
    if (await iii.ui.toast('Put away', { action: 'Undo' })) putAway(it, false)
  }
  return <IconButton testTag={props.testTag} icon="x" label="Put away" onPress={() => void away()} />
}

function Actions(props: { need: Need; world: World; small?: boolean }) {
  const n = () => props.need
  const env = () => n().env
  /** What waits is a version: its own page says all it asks. */
  const closer = (kind: 'outline' | 'primary' = 'outline') => (
    <Button
      testTag={`open:${n().key}`}
      kind={kind}
      small={props.small}
      onPress={() => {
        const held = n().kind === 'held' ? n().deployment : null
        if (held) openDeploy(env(), held.id)
        else openEnv(env(), null)
      }}
    >
      Look closer
    </Button>
  )
  const again = () => (
    <Show when={n().agent}>
      {(h) => (
        <Again
          of={h()}
          given={h().moment}
          testTag={`hand:${n().key}`}
          env={env()}
          world={props.world}
          kind={n().kind === 'back' ? 'primary' : 'outline'}
          small={props.small}
        />
      )}
    </Show>
  )
  return (
    <Choose>
      {/* What is off is turned on from its own page: another version doesn't start it. */}
      <Match when={['changed', 'off', 'part'].includes(n().kind) || env().status === 'stopped'}>{closer()}</Match>
      <Match when={n().kind === 'failing'}>
        <BackButton
          env={env()}
          world={props.world}
          deployments={props.world.known(env().id).deployments}
          small={props.small}
        />
        {again()}
        {closer()}
      </Match>
      <Match when={n().kind === 'back' && n().agent}>
        {(h) => (
          <>
            {again()}
            <Button
              testTag={`agent:${n().key}`}
              kind="outline"
              small={props.small}
              onPress={() => openAgent(h().handoff)}
            >
              See what it did
            </Button>
          </>
        )}
      </Match>
      <Match when={n().kind === 'held'}>{closer()}</Match>
      <Match when={n().kind === 'question'}>
        <Button
          testTag={`answer:${n().key}`}
          kind="primary"
          small={props.small}
          onPress={() => n().agent && openAgent(n().agent?.handoff ?? '')}
        >
          Answer
        </Button>
        {closer()}
      </Match>
      <Match when={n().kind === 'failed' && n().deployment}>
        {(d) => (
          <Button
            testTag={`why:${n().key}`}
            kind="primary"
            small={props.small}
            onPress={() => openDeploy(env(), d().id)}
          >
            See why
          </Button>
        )}
      </Match>
      <Match when={n().ready}>
        {(ready) => (
          <>
            <Button
              testTag={`versions:${n().key}`}
              kind="outline"
              small={props.small}
              onPress={() => void iii.nav.push('versions', { project: ready().project.id })}
            >
              See them
            </Button>
            <WayUp ready={ready()} testTag={`up:${n().key}`} small={props.small} />
          </>
        )}
      </Match>
    </Choose>
  )
}

/** What it is, and the way to put away what came back. */
export function NeedTitle(props: { need: Need; waiting: Crossing | null; small?: boolean }) {
  const n = () => props.need
  /** What an agent asks is others' text: large, and never bold. */
  const role = () => {
    if (n().kind === 'question') return props.small ? 'body' : 'large'
    return props.small ? 'strong' : 'heading'
  }
  return (
    <Row gap={8}>
      <Text role={role()} weight={1} maxLines={props.small ? 3 : 4} testTag="need-title">
        {n().ready ? readyTitle(n().ready as Ready, props.waiting) : n().title}
      </Text>
      <Show when={n().kind === 'back' && n().agent}>{(h) => <PutAway of={h()} testTag={`away:${n().key}`} />}</Show>
    </Row>
  )
}

/** What is known beside it. */
export const NeedDetail = (props: { need: Need; small?: boolean }) => (
  <Show
    when={props.need.fresh}
    fallback={
      <Text
        role={props.small ? 'small' : undefined}
        tone="secondary"
        maxLines={props.small ? 3 : 4}
        visible={!!props.need.detail}
      >
        {props.need.detail}
      </Text>
    }
  >
    {(fresh) => <Until of={fresh()} />}
  </Show>
)

export function NeedCard(props: { need: Need; world: World; hue: Hue; waiting: Crossing | null }) {
  const n = () => props.need
  const env = () => n().env
  const kind = () => KIND[n().kind]
  const day = createMemo(() => props.world.bars(env()))
  const bars = createMemo(() => lastHours(day(), 3))
  const span = () => ({ from: bars().from, to: bars().from + bars().requests.length * bars().every })
  return (
    <Card testTag={n().key} tone={kind().card} gap={12}>
      <Row gap={8} align="center">
        <Icon name={kind().icon} tone={kind().tone} size={16} />
        <Text role="smallStrong" tone={kind().tone} maxLines={1} weight={1}>
          {kind().word}
        </Text>
        <EnvTag env={env()} onPress={() => openEnv(env(), null)} />
      </Row>
      <Row gap={6} align="center">
        <StatusDot hue={props.hue} />
        {/* A long one takes what the hour leaves, and no more. */}
        <Text role="small" maxLines={1} overflow="middle" weight={env().project.length > 22 ? 3 : undefined}>
          {`${env().project},`}
        </Text>
        <Column weight={2}>
          <Show
            when={n().kind === 'changed' ? n().since : n().kind === 'failing' && n().since}
            fallback={<Timestamp at={n().since} style="relative" role="small" tone="muted" />}
          >
            <Dated words="since" at={n().since} style={hourOf(n().since)} />
          </Show>
        </Column>
      </Row>
      <NeedTitle need={n()} waiting={props.waiting} />
      <Show when={['failing', 'changed'].includes(n().kind) && bars().requests.length > 0}>
        <Column gap={2}>
          <Marks
            versions={marksIn(props.world.known(env().id).deployments ?? [], span(), span().to)}
            span={span()}
            width={Math.min(about(64), 326)}
            serving={env().current?.id ?? null}
          />
          <DayBars
            bars={bars()}
            hue={props.hue}
            height={56}
            at={null}
            label={`${env().project} ${env().name}, the last three hours`}
          />
        </Column>
      </Show>
      <NeedDetail need={n()} />
      <NeedActions need={n()} world={props.world} />
    </Card>
  )
}

const DONE = (d: Deployment): number => d.stages.filter((s) => s.status === 'passed' || s.status === 'skipped').length
const farOf = (d: Deployment): number => DONE(d) / Math.max(1, d.stages.length)

/** A version on its way: how far it came, and for how long. */
export function GoingCard(props: { env: Env; deployment: Deployment; hue: Hue }) {
  const d = () => props.deployment
  return (
    <Card testTag={`going:${d().id}`} gap={10} onPress={() => openDeploy(props.env, d().id)}>
      <Row gap={12} align="center">
        <Release state="coming" done={farOf(d())} size="large" label={null} />
        <Column weight={1} gap={2}>
          <Text role="strong" maxLines={2}>
            {`#${d().number} is going live on ${props.env.project}${props.env.production ? '' : ` ${props.env.name}`}`}
          </Text>
          <Small maxLines={1}>{d().message || doing(d())}</Small>
        </Column>
        <Timestamp at={d().startedAt ?? d().createdAt} style="elapsed" role="code" tone="muted" />
      </Row>
      <Stages
        done={DONE(d())}
        of={d().stages.length}
        label={`${doing(d())}, step ${Math.min(DONE(d()) + 1, d().stages.length)} of ${d().stages.length}`}
      />
    </Card>
  )
}
