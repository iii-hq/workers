/** What needs the person: a card each, one sentence and the action beside it. */

import {
  Button,
  Card,
  Column,
  createMemo,
  type Hue,
  Icon,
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
import { backKey, goBack, isBusy } from '../actions'
import type { Commit, Deployment, Env } from '../model/api'
import { lastHours } from '../model/day'
import type { Need } from '../model/needs'
import { between, marksIn, type Ready, wayBack } from '../model/versions'
import { doing, lasting, many } from '../model/words'
import { useCanWrite, type World } from '../store'
import { DayBars, Marks } from './clock'
import { openAgent } from './hand'
import { Held } from './held'
import { EnvTag, HoldButton, Small } from './parts'
import { Release, Stages } from './release'
import { WayUp } from './up'
import { openDeploy } from './version'

export const openEnv = (env: Env, at?: number | null): void =>
  void iii.nav.push('env', { id: env.id, ...(at ? { at } : {}) })

const KIND: Record<Need['kind'], { word: string; icon: IconName; tone: Tone; card: Tone }> = {
  failing: { word: 'Failing', icon: 'square', tone: 'danger', card: 'danger' },
  held: { word: 'Waits for you', icon: 'circle-dashed', tone: 'attention', card: 'attention' },
  question: { word: 'An agent asks', icon: 'message-circle-question-mark', tone: 'attention', card: 'attention' },
  failed: { word: 'Didn’t go live', icon: 'square', tone: 'danger', card: 'default' },
  ready: { word: 'Ready to go up', icon: 'arrow-big-up', tone: 'muted', card: 'default' },
}

/** `shop has 5 commits waiting on staging`, once the branch says how many. */
export function readyTitle(ready: Ready, commits: readonly Commit[] | null): string {
  const b = commits && between(commits, ready.from.current?.sha ?? null, ready.to.current?.sha ?? null)
  const n = b?.commits.length ?? 0
  const what = !n ? 'something new' : b?.more ? `more than ${many(n, 'commit')}` : many(n, 'commit')
  return `${ready.project.name} has ${what} waiting on ${ready.from.name}`
}

/** The way back to the version before, held: with what it does in a line under it. */
export function BackButton(props: {
  env: Env
  deployments: readonly Deployment[] | null | undefined
  small?: boolean
  weight?: number
}) {
  const can = useCanWrite()
  const back = createMemo(() => (can() ? wayBack(props.deployments ?? []) : null))
  return (
    <Show when={back()}>
      {(b) => (
        <HoldButton
          testTag={`back:${props.env.id}`}
          production={props.env.production}
          icon="undo-2"
          small={props.small}
          weight={props.weight}
          loading={isBusy(backKey(props.env))}
          onHeld={() => void goBack(props.env, b())}
        >
          {`Back to #${b().target.number}`}
        </HoldButton>
      )}
    </Show>
  )
}

/** What answers a need: the fields of a version that waits, then the actions, the likeliest first. */
export function NeedActions(props: { need: Need; world: World; commits: readonly Commit[] | null; small?: boolean }) {
  const waits = () => (props.need.kind === 'held' ? props.need.deployment : null)
  const actions = () => <Actions need={props.need} world={props.world} commits={props.commits} small={props.small} />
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

function Actions(props: { need: Need; world: World; commits: readonly Commit[] | null; small?: boolean }) {
  const n = () => props.need
  const env = () => n().env
  const closer = (kind: 'outline' | 'primary' = 'outline') => (
    <Button testTag={`open:${n().key}`} kind={kind} small={props.small} onPress={() => openEnv(env(), null)}>
      Look closer
    </Button>
  )
  return (
    <Choose>
      <Match when={n().kind === 'failing'}>
        <BackButton env={env()} deployments={props.world.known(env().id).deployments} small={props.small} />
        {closer()}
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
            <WayUp
              ready={ready()}
              commits={props.commits}
              world={props.world}
              testTag={`pull:${n().key}`}
              small={props.small}
              brief
            />
          </>
        )}
      </Match>
    </Choose>
  )
}

export const titleOfNeed = (n: Need, commits: readonly Commit[] | null): string =>
  n.ready ? readyTitle(n.ready, commits) : n.title

export function NeedCard(props: { need: Need; world: World; hue: Hue; commits: readonly Commit[] | null }) {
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
        <Text role="small" maxLines={1} overflow="middle" weight={env().project.length > 22 ? 1 : undefined}>
          {`${env().project},`}
        </Text>
        <Show
          when={n().kind === 'failing' && n().since}
          fallback={<Timestamp at={n().since} style="relative" role="small" tone="muted" />}
        >
          <Small>since</Small>
          <Timestamp at={n().since} style="time" role="small" tone="muted" />
        </Show>
      </Row>
      {/* What an agent asks is its own text: large, and never bold. */}
      <Text role={n().kind === 'question' ? 'large' : 'heading'} maxLines={4}>
        {titleOfNeed(n(), props.commits)}
      </Text>
      <Show when={n().kind === 'failing' && bars().requests.length > 0}>
        <Column gap={2}>
          <Marks
            versions={marksIn(props.world.known(env().id).deployments ?? [], span(), span().to)}
            span={span()}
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
      <Show when={n().detail}>
        <Text tone="secondary" maxLines={4}>
          {n().detail}
        </Text>
      </Show>
      <NeedActions need={n()} world={props.world} commits={props.commits} />
    </Card>
  )
}

const DONE = (d: Deployment): number => d.stages.filter((s) => s.status === 'passed' || s.status === 'skipped').length
const share = (d: Deployment): number => DONE(d) / Math.max(1, d.stages.length)

/** A version on its way: how far it came, and for how long. */
export function GoingCard(props: { env: Env; deployment: Deployment; hue: Hue }) {
  const d = () => props.deployment
  return (
    <Card testTag={`going:${d().id}`} gap={10} onPress={() => openDeploy(props.env, d().id)}>
      <Row gap={12} align="center">
        <Release state="coming" done={share(d())} size="large" />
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

/** What a way back gives, in a line: `#56 ran 20 hours before it`. */
export const backLine = (deployments: readonly Deployment[] | null | undefined): string | null => {
  const b = wayBack(deployments ?? [])
  if (!b) return null
  return b.served ? `Press and hold. #${b.target.number} served for ${lasting(b.served)} before it.` : 'Press and hold.'
}
