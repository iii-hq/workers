/** One version, from the moment it is asked for: on its way, live, or what stopped it. */

import {
  type Accessor,
  Button,
  CodeView,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  type Hue,
  iii,
  type JSX,
  type JsonObject,
  Match,
  Row,
  Scroll,
  Segmented,
  Show,
  Spinner,
  Text,
  Timestamp,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { isBusy, type Problem, sendAgain, sendKey } from '../actions'
import type { Changes, Deployment, Env, FileSide, Line } from '../model/api'
import { around, clock, nextOf, type Spot, spotIn, stepsOf, turnsOf } from '../model/deploys'
import { beforeIt, isGoing, isWhole } from '../model/versions'
import { failedTitle, reasonOf, stageName, titleOf } from '../model/words'
import {
  changesAsk,
  deploymentAsk,
  FN,
  fileAsk,
  useCanWrite,
  useRead,
  useStream,
  useWorld,
  type World,
  wordsAsk,
} from '../store'
import { Approve, LetGo, useWaitingFor, waitTitle } from '../ui/approve'
import { EnvFrame } from '../ui/envframe'
import { CancelButton, GoingTitle, Tower } from '../ui/going'
import { HandButton } from '../ui/hand'
import { Deed, Deeds, Footed, Heading, HoldButton, How, room, Small, StateMark, share } from '../ui/parts'
import { type History, logOf, OpenChanges, pairOf, Sent, Strip, useHistory, VersionDetail, Words } from '../ui/version'

export function DeployPage(props: { params: JsonObject }) {
  const [env, id] = [String(props.params.env ?? ''), String(props.params.id ?? '')]
  const world = useWorld(() => [env])
  return (
    <EnvFrame world={world} id={env} testTag="deploy">
      {(e, hue) => <Version world={world} env={e} hue={hue} id={id} />}
    </EnvFrame>
  )
}

function Version(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; id: string }) {
  const h = useHistory(props.world, props.env)
  const listed = createMemo(() => h.all().find((d) => d.id === props.id) ?? null)
  const moving = createMemo(() => isGoing(listed()))
  const kept = useRead<Deployment>(() => deploymentAsk(props.env(), props.id, moving()))
  /** The list knows first that it is over, the page of one knows its stages: the one further on is the truth. */
  const d = createMemo(() => {
    const [one, all] = [kept().value, listed()]
    return !one ? all : all && isGoing(one) && !isGoing(all) ? all : one
  })
  useStream(
    () => (isGoing(d()) ? props.env() : undefined),
    () => props.id,
  )
  /**
   * What a person sends from here is a new version, and this page is that one
   * from then on: by its id, or as the one that comes to take this one's
   * place, where iii cloud didn't say which it is.
   */
  const me = usePage()
  const [sent, setSent] = createSignal(false)
  const goOn = (id: string) => void iii.nav.replace(me, 'deploy', { env: props.env().id, id })
  const onSent = (as: { id: string | null }) => (as.id ? goOn(as.id) : setSent(true))
  const newer = () => {
    const v = d()
    return v ? (nextOf(v, h.all())?.d ?? h.all().find((x) => x.number > v.number)) : null
  }
  createEffect(() => {
    const id = sent() && newer()?.id
    if (id) goOn(id)
  })
  return (
    <Show
      when={d()}
      fallback={
        <Column weight={1} padding={24}>
          <Show when={kept().error} fallback={<Spinner />}>
            <Text tone="muted" testTag="no-version">
              This version can’t be read: it may be too old, or not here any more.
            </Text>
          </Show>
        </Column>
      }
    >
      {(v) => (
        <Choose>
          <Match when={isGoing(v())}>
            <Going history={h} d={v()} hue={props.hue()} />
          </Match>
          <Match when={v().status === 'failed'}>
            <Failed history={h} d={v()} hue={props.hue()} onSent={onSent} />
          </Match>
          <Match when={true}>
            <Over history={h} d={v()} hue={props.hue()} onSent={onSent} />
          </Match>
        </Choose>
      )}
    </Show>
  )
}

/** `#1234`, before how far it got. */
const NUMBER = 56

/** A page's own frame: what is read, and what can be done always in reach under it. */
function Frame(props: { children: JSX.Element; foot?: JSX.Element; footed: boolean; aside?: JSX.Element }) {
  return (
    <Row weight={1} align="stretch">
      <Column weight={6}>
        <Footed
          gap={20}
          padding={room() === 'phone' ? [16, 16, 24, 16] : [20, 24, 28, 24]}
          foot={
            <Show when={props.footed}>
              <Divider />
              <Deeds padding={[12, 16]} testTag="foot">
                {props.foot}
              </Deeds>
            </Show>
          }
        >
          {props.children}
        </Footed>
      </Column>
      <Show when={props.aside && room() === 'desk'}>
        <Divider vertical />
        {/* Lines of a log are long: it has as much of the page as the steps, or near it. */}
        <Column weight={5} testTag="aside">
          <Scroll weight={1}>
            <Column gap={20} padding={[20, 24]}>
              {props.aside}
            </Column>
          </Scroll>
        </Column>
      </Show>
    </Row>
  )
}

const LogButton = (props: { env: Env; d: Deployment }) => (
  <Show when={logOf(props.env, props.d)}>
    {(open) => (
      <Deed own>
        <Button testTag="log" kind="outline" onPress={() => open()()}>
          Log
        </Button>
      </Deed>
    )}
  </Show>
)

function Going(props: { history: History; d: Deployment; hue: Hue }) {
  const env = () => props.history.env()
  const [file, setFile] = createSignal<string | null>(null)
  const words = (most: number) => (
    <Words env={env()} deployment={props.d} moving most={most} title="WHAT IT SAYS" newest />
  )
  return (
    <Frame
      footed
      aside={words(40)}
      foot={
        <>
          <LogButton env={env()} d={props.d} />
          <CancelButton env={env()} d={props.d} />
        </>
      }
    >
      <How env={env()} hue={props.hue} world={props.history.world} />
      <GoingTitle history={props.history} d={props.d} />
      <Tower history={props.history} d={props.d} />
      <Show when={room() !== 'desk'}>{words(6)}</Show>
      <Show when={env().current}>
        {(serving) => (
          <OpenChanges
            of={pairOf(props.history.world, env(), serving().id, props.d.id)}
            title={`WHAT IT CHANGES IN #${serving().number}`}
            most={room() === 'desk' ? 12 : 6}
            file={file()}
            onFile={setFile}
          />
        )}
      </Show>
    </Frame>
  )
}

type OnSent = (as: { id: string | null }) => void
/** One that is over and didn't fail, or waits for an answer. */
function Over(props: { history: History; d: Deployment; hue: Hue; onSent: OnSent }) {
  const h = () => props.history
  const env = () => h().env()
  const turn = createMemo(
    () =>
      turnsOf([
        props.d,
        ...h()
          .all()
          .filter((x) => x.id !== props.d.id),
      ])[0],
  )
  const waits = () => props.d.status === 'needs_action'
  const asked = useWaitingFor(env, () => props.d, untrack(h).world)
  const title = () => {
    const n = `#${props.d.number}`
    if (waits()) return waitTitle(asked)
    if (props.d.current) return `${n} is live`
    if (props.d.status === 'ready') return `${n} served before`
    const next = turn().next
    return next?.same ? `${n} went up as #${next.d.number}` : `${n} never went live`
  }
  const Detail = () => <VersionDetail history={h()} turn={turn()} most={12} bare />
  /** On a desk what is in it stands beside what it waits for. */
  const beside = () => waits() && room() === 'desk'
  return (
    <Frame footed={waits()} foot={<LetGo of={asked} onSent={props.onSent} />} aside={beside() ? <Detail /> : undefined}>
      <How env={env()} hue={props.hue} world={h().world} />
      <Column gap={4}>
        <Text role="title" size={room() === 'phone' ? 28 : 26} maxLines={4} testTag="version-title">
          {title()}
        </Text>
        <Text tone="secondary" maxLines={3}>
          {titleOf(props.d, h().all())}
        </Text>
        <Sent history={h()} d={props.d} />
      </Column>
      <Show when={waits()}>
        <Approve of={asked} />
      </Show>
      <Show when={!beside()}>
        <Detail />
      </Show>
      <Show when={!waits()}>
        <Words env={env()} deployment={props.d} moving={false} most={10} title="ITS LAST WORDS" />
      </Show>
    </Frame>
  )
}

function Failed(props: { history: History; d: Deployment; hue: Hue; onSent: OnSent }) {
  const h = () => props.history
  const env = () => h().env()
  const d = () => props.d
  const all = () => h().all()
  const before = createMemo(() => beforeIt(all(), d()))
  const log = useRead<readonly Line[]>(() => wordsAsk(env(), d().id, false))
  const changes = useRead<Changes>(() => {
    const b = before()
    return b && h().world.can(FN.changes) ? changesAsk(env(), b.id, d().id) : null
  })
  const spot = createMemo(() =>
    spotIn(
      log().value ?? [],
      (changes().value?.files ?? []).filter((f) => !f.secret && f.status !== 'removed').map((f) => f.path),
    ),
  )
  const steps = createMemo(() => stepsOf(d(), all()))
  const stopped = () => steps().find((s) => s.status === 'failed')
  const newest = () => all()[0]?.id === d().id
  const place = (s: Spot | null) => (s ? `${s.file.split('/').pop()}, line ${s.line}. ` : '')
  const kept = () =>
    before()
      ? `#${before()?.number} kept serving.`
      : isWhole(all())
        ? 'Nothing served before it.'
        : 'What served before it isn’t among the versions that were read.'
  const problem = (): Problem => ({
    from: d().startedAt ?? d().createdAt,
    to: d().finishedAt ?? Date.now(),
    says: `#${d().number} failed: ${failedTitle(d())}`,
    deployment: d().id,
    worker: d().failure?.worker ?? null,
    failed: true,
  })
  const gets = () => [
    'where it stopped',
    'its last lines',
    ...(changes().value?.files.length ? [`what #${d().number} changed`] : []),
  ]
  const can = useCanWrite()
  const again = () => void sendAgain(env(), d()).then((as) => as && props.onSent(as))
  const canRetry = () => can() && newest() && env().status === 'active'
  const Far = () => (
    <Column gap={8} testTag="how-far">
      <Heading title="HOW FAR IT GOT" />
      <Show when={before()}>
        {(b) => (
          <Row gap={12} align="center">
            <Column width={NUMBER}>
              <Text role="codeSmall" maxLines={1}>
                {`#${b().number}`}
              </Text>
            </Column>
            <Column weight={1}>
              <Strip steps={stepsOf(b(), all())} label={`#${b().number} went all the way`} />
            </Column>
          </Row>
        )}
      </Show>
      <Row gap={12} align="center">
        <Column width={NUMBER}>
          <Text role="codeSmall" tone="danger" maxLines={1}>
            {`#${d().number}`}
          </Text>
        </Column>
        <Column weight={1}>
          <Strip
            testTag="strip"
            steps={steps()}
            label={`#${d().number} stopped at ${stageName(d().failure?.stage ?? '')}`}
          />
        </Column>
      </Row>
      <Row gap={6} align="center" justify="spaceBetween" wrap>
        <Text role="small" tone="danger" maxLines={2} testTag="stopped">
          {`${stageName(d().failure?.stage ?? stopped()?.name ?? 'On its way')}${stopped()?.took ? `, after ${clock(stopped()?.took ?? 0)}` : ''}`}
        </Text>
        <Small maxLines={1}>{before() ? 'visitors never moved' : ''}</Small>
      </Row>
    </Column>
  )
  const Said = () => (
    <Words env={env()} deployment={d()} moving={false} most={room() === 'phone' ? 8 : 14} title="ITS LAST WORDS" />
  )
  const wide = () => room() !== 'phone'
  return (
    <Frame
      footed
      foot={
        <>
          <Show when={canRetry()}>
            <Deed>
              <Show
                when={env().production}
                fallback={
                  <Button
                    testTag="retry"
                    kind="outline"
                    weight={share()}
                    loading={isBusy(sendKey(env()))}
                    onPress={again}
                  >
                    Try it again
                  </Button>
                }
              >
                <HoldButton
                  testTag="retry"
                  production
                  kind="outline"
                  weight={share()}
                  loading={isBusy(sendKey(env()))}
                  onHeld={again}
                >
                  Try it again
                </HoldButton>
              </Show>
            </Deed>
          </Show>
          <HandButton env={env()} world={h().world} problem={problem} gets={gets} kind="primary" fill />
          <Show when={!canRetry() && !h().world.canHand()}>
            <Small weight={1} align="center" maxLines={2} testTag="after">
              {newest() ? 'Push a fix, and it goes up by itself' : `#${all()[0]?.number} came after it`}
            </Small>
          </Show>
        </>
      }
    >
      <How env={env()} hue={props.hue} world={h().world}>
        <StateMark state="failing" />
        <Text role="smallStrong" tone="danger">
          {`#${d().number} failed at ${stageName(d().failure?.stage ?? stopped()?.name ?? 'its way')},`}
        </Text>
        <Timestamp at={d().finishedAt ?? d().createdAt} style="dateTime" role="small" tone="muted" />
      </How>
      <Column gap={6}>
        <Text role="title" size={wide() ? 26 : 28} maxLines={4} testTag="failed-title">
          {failedTitle(d())}
        </Text>
        <Text tone="secondary" maxLines={6} testTag="failed-why">
          {[reasonOf(d()), `${place(spot())}${kept()}`].filter((x) => x).join(' ')}
        </Text>
      </Column>
      <Show when={spot() && before()}>
        <Excerpt env={env()} spot={spot() as Spot} before={before() as Deployment} d={d()} />
      </Show>
      <Show
        when={wide()}
        fallback={
          <>
            <Far />
            <Said />
          </>
        }
      >
        <Row gap={28} align="start">
          <Column weight={1}>
            <Far />
          </Column>
          <Column weight={1}>
            <Said />
          </Column>
        </Row>
      </Show>
    </Frame>
  )
}

/** The lines the log points at, as they are in the version that failed and in the one before it. */
function Excerpt(props: { env: Env; spot: Spot; before: Deployment; d: Deployment }) {
  const [side, setSide] = createSignal(1)
  const kept = useRead<{ from: FileSide; to: FileSide }>(() =>
    fileAsk(props.env, props.spot.file, props.before.id, props.d.id),
  )
  const seen = createMemo(() => {
    const f = kept().value
    const text = f && (side() ? f.to : f.from).text
    return typeof text === 'string' ? around(text, props.spot.line, room() === 'phone' ? 4 : 6) : null
  })
  const bad = () => (side() ? props.spot.line : null)
  return (
    <Show when={kept().value}>
      <Column gap={8} testTag="excerpt">
        <Row gap={12} align="center">
          <Text role="codeSmall" weight={1} maxLines={1} overflow="middle">
            {props.spot.file}
          </Text>
          <Segmented
            testTag="side"
            compact
            options={[`#${props.before.number}`, `#${props.d.number}`]}
            selected={side()}
            onSelect={(i: number) => setSide(i)}
          />
        </Row>
        <Show
          when={seen()}
          fallback={
            <Small>{side() ? 'These lines can’t be shown' : 'It isn’t in this version, or not so far down'}</Small>
          }
        >
          {(s) => (
            <CodeView
              testTag="code"
              text={s().text}
              language={props.spot.file.split('.').pop()}
              lineNumbers
              startLine={s().from}
              highlight={bad() === null ? null : [bad() as number]}
            />
          )}
        </Show>
        <Text role="small" tone="danger" maxLines={4} visible={!!side()} testTag="says">
          {`Line ${props.spot.line}: ${props.spot.says}`}
        </Text>
      </Column>
    </Show>
  )
}
