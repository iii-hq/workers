/**
 * A version that waits for a person, brick on brick from the ground: what it
 * has, what is still missing in it, and the address on top. Each is answered
 * in its place, and one hold at the foot lets it go on, with a yes to what is
 * said here and to nothing else.
 */

import {
  type Accessor,
  Button,
  Column,
  createMemo,
  For,
  Icon,
  iii,
  type JSX,
  Row,
  Show,
  Spinner,
  Text,
} from '@iii-dev/native-ui'
import { given, isBusy, nowHas, sendAgain, sendKey, versionKey, waitsFor } from '../actions'
import { mayChange, SAVE } from '../actions-inside'
import type { Deployment, Env } from '../model/api'
import { sum } from '../model/day'
import { missingOf } from '../model/needs'
import { bringsOf, hostOf } from '../model/settings'
import { asksYes, type Review } from '../model/up'
import { and, shareText } from '../model/words'
import { again, answerOf, type Kept, planAsk, useCanWrite, useRead, useWait, type World } from '../store'
import { Brick, Hatch, ROW, Shell } from './bricks'
import { Value } from './held'
import { Lack } from './lack'
import { Dated, HoldButton, room, Small } from './parts'

export interface Waiting {
  env: Accessor<Env>
  d: Accessor<Deployment>
  world: World
  plan: Accessor<Kept<Review | null>>
  /** That is still being read, and not for too long. */
  waits: Accessor<boolean>
  /** What still has no value, and who reads it. */
  lacks: Accessor<readonly { name: string; readers: readonly string[] }[]>
  yes: Accessor<readonly string[]>
}

/** What a version waits for, by iii cloud's own review of it now, and by what it said when it stopped. */
export function useWaitingFor(env: Accessor<Env>, d: Accessor<Deployment>, world: World): Waiting {
  const ask = () =>
    d().status === 'needs_action' && d().sha && !d().uploaded ? planAsk(env(), d().sha as string) : null
  const plan = useRead(ask)
  const waits = useWait(() => answerOf(plan()) === undefined && ask()?.key)
  const lacks = createMemo(() => {
    const now = plan().value?.lacks
    const names = [...new Set([...missingOf(d()), ...(now ?? []).map((x) => x.name)])].filter(
      (name) => !given(d()).has(name),
    )
    return names.map((name) => ({ name, readers: now?.find((x) => x.name === name)?.readers ?? [] }))
  })
  return { env, d, world, plan, waits, lacks, yes: createMemo(() => asksYes(plan().value ?? null)) }
}

/** `needs one secret`, `waits for your yes`, `can go on`. */
export function waitTitle(of: Waiting): string {
  const [n, lacks] = [of.lacks().length, of.plan().value?.blocks.length ?? 0]
  if (n) return `#${of.d().number} needs ${n === 1 ? 'one secret' : `${n} values`}`
  if (lacks) return `#${of.d().number} can’t go on as it is`
  if (of.yes().length || !given(of.d()).size) return `#${of.d().number} waits for your yes`
  return `#${of.d().number} can go on`
}

export function Approve(props: { of: Waiting }) {
  const { env, d, world, plan } = props.of
  const review = () => plan().value ?? null
  const envs = () => world.projects().find((p) => p.id === env().projectId)?.envs ?? []
  /** Where the same commit serves already. */
  const tried = createMemo(() => envs().find((e) => e.id !== env().id && e.current?.sha && e.current.sha === d().sha))
  const steps = createMemo(() => bringsOf(review(), env().current?.number ?? null, hostOf(env().url)))
  /** What it does before it serves, as said on any page; what it makes has a brick of its own here. */
  const does = () => steps().slice(review()?.makes.length ? 1 : 0, -1)
  const Line = (row: { brick: JSX.Element; title: string; detail?: string; testTag?: string }) => (
    <Row gap={16} align="start" testTag={row.testTag} a11yLabel={[row.title, row.detail].filter((x) => x).join('. ')}>
      {row.brick}
      <Column weight={1} gap={2} padding={[2, 0, 10, 0]}>
        <Text role="strong" maxLines={3}>
          {row.title}
        </Text>
        <Show when={row.detail}>{(text) => <Small maxLines={3}>{text()}</Small>}</Show>
      </Column>
    </Row>
  )
  /** A row is at least as tall as its brick and the line that parts it from the next. */
  const cell = (brick: JSX.Element) => (
    <Column width={26} height={ROW.tall}>
      {brick}
    </Column>
  )
  const solid = () => cell(<Brick h={ROW.tall} label={null} />)
  const lacking = () => cell(<Hatch h={ROW.tall} />)
  return (
    <Column gap={0} testTag="approve">
      <Line
        testTag="brick:address"
        brick={cell(<Shell h={ROW.tall} />)}
        title={hostOf(env().url) ?? 'Its address'}
        detail={
          env().current ? `#${env().current?.number} serves until then, and is kept` : 'Nothing serves there so far'
        }
      />
      <For each={props.of.lacks()}>
        {(x) => (
          <Row gap={16} align="start" testTag={`brick:${x.name}`}>
            {lacking()}
            <Column weight={1} padding={[2, 0, 16, 0]}>
              <Show
                when={world.can(SAVE)}
                fallback={
                  <Column gap={8}>
                    <Text role="code">{x.name}</Text>
                    <Value env={env()} deployment={d()} name={x.name} world={world} />
                  </Column>
                }
              >
                <Lack
                  name={x.name}
                  readers={x.readers}
                  to={env()}
                  envs={envs()}
                  world={world}
                  onGiven={() => nowHas(d(), x.name)}
                />
              </Show>
            </Column>
          </Row>
        )}
      </For>
      <For each={review()?.blocks ?? []}>
        {(text) => <Line testTag="brick:block" brick={lacking()} title={text} detail="It is put right in the code." />}
      </For>
      <For each={review()?.makes ?? []}>
        {(what) => (
          <Line
            testTag="brick:makes"
            brick={lacking()}
            title={`It makes ${what}`}
            detail="It is there from then on. It asks you first."
          />
        )}
      </For>
      <For each={review()?.replaces ?? []}>
        {(x) => (
          <Line
            testTag="brick:replaces"
            brick={lacking()}
            title={x.words.join(', ') || `The file sets ${x.setting}`}
            detail={`The file sets ${x.setting}, and somebody set it by hand here. The file wins.`}
          />
        )}
      </For>
      <For each={[...given(d())]}>
        {(name) => <Line testTag={`has:${name}`} brick={solid()} title={`${name} has its value`} />}
      </For>
      <Show when={d().message || d().sha}>
        <Line
          testTag="brick:code"
          brick={solid()}
          title={d().message || 'Its code'}
          detail={['The code', d().sha?.slice(0, 7)].filter((x) => x).join(', ')}
        />
      </Show>
      <For each={does()}>{(s) => <Line testTag="brick:does" brick={solid()} title={s.title} detail={s.detail} />}</For>
      <Show when={tried()}>
        {(t) => (
          <Row gap={16} align="start" testTag="brick:tried">
            {solid()}
            <Column weight={1} gap={2} padding={[2, 0, 10, 0]}>
              <Dated words={`In ${t().name} since`} at={t().current?.finishedAt} tone="default" strong wrap />
              <Small visible={sum(t().bars.requests) > 0}>
                {`${shareText(sum(t().bars.errors), sum(t().bars.requests))} there in the last 24 h.`}
              </Small>
            </Column>
          </Row>
        )}
      </Show>
      <Show when={!plan().value && !!d().sha && !d().uploaded}>
        <Show when={plan().error || !props.of.waits()} fallback={<Spinner padding={4} />}>
          <Row gap={8} align="center" testTag="unread">
            <Icon name="triangle-alert" size={16} tone="muted" />
            <Small weight={1} maxLines={3}>
              What else it does couldn’t be read.
            </Small>
            <Button testTag="read-again" kind="ghost" small onPress={() => again((key) => key.startsWith('plan '))}>
              Try again
            </Button>
          </Row>
        </Show>
      </Show>
    </Column>
  )
}

/** One hold for all of it, or what comes before that. */
export function LetGo(props: { of: Waiting; onSent: (as: { id: string | null }) => void }) {
  const { env, d, world, plan } = props.of
  const canWrite = useCanWrite()
  const n = () => props.of.lacks().length
  const may = () => mayChange(world, env())
  /** Without its review nobody knows what a yes would be to; what only waited for a value goes on as it did. */
  const blind = () => !plan().value && !given(d()).size
  const says = (): string => {
    if (n()) return env().current ? `#${env().current?.number} serves until then.` : 'Nothing serves there so far.'
    if (plan().value?.blocks.length) return 'It is put right in the code, and goes up as a new version.'
    if (d().uploaded || !d().sha) return 'Its code was sent here, and has no commit: send it again from where it came.'
    if (!canWrite()) return 'It can’t be sent from here: this worker only reads.'
    if (props.of.yes().length && !may()) return 'Only an owner or an admin says yes to it. Ask an owner of the team.'
    if (props.of.waits()) return 'Reading what it asks…'
    if (blind()) return 'What it asks couldn’t be read, so nobody can say yes to it.'
    if (props.of.yes().length) return `You say yes to this: ${and(props.of.yes())}.`
    return env().current ? `#${env().current?.number} serves until it is ready.` : 'Nothing serves there so far.'
  }
  const able = () =>
    canWrite() &&
    !!d().sha &&
    !d().uploaded &&
    !plan().value?.blocks.length &&
    !blind() &&
    (may() || !props.of.yes().length)
  return (
    <Column gap={8} weight={1}>
      <Row>
        <Show
          when={!n()}
          fallback={
            <Button testTag="first" kind="primary" weight={1} enabled={false}>
              {n() === 1 ? 'Give the secret first' : `Give the ${n()} values first`}
            </Button>
          }
        >
          <Show when={able()}>
            <HoldButton
              testTag={`send:${d().id}`}
              production={env().production}
              weight={1}
              enabled={iii.env.online && !props.of.waits()}
              loading={isBusy(versionKey(env()))}
              looking={waitsFor(sendKey(env()), versionKey(env()))}
              what={[env(), d(), plan().value ?? null]}
              send={sendAgain}
              onSent={(as) => as && props.onSent(as)}
            >
              {`Hold to let #${d().number} go on`}
            </HoldButton>
          </Show>
        </Show>
      </Row>
      <Small align={room() === 'desk' ? 'start' : 'center'} maxLines={3} testTag="go-says">
        {says()}
      </Small>
    </Column>
  )
}
