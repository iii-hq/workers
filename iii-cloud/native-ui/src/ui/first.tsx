/**
 * An environment nothing was ever deployed to: what it will be made of, the
 * values it waits for, given in their place, and one hold that puts it
 * online. The same picture fills as it goes up.
 */

import { type Accessor, Button, Column, createMemo, For, iii, Row, Show, Spinner, Text } from '@iii-dev/native-ui'
import { isBusy, sendUp, upKey, versionKey, waitsFor } from '../actions'
import { mayChange } from '../actions-inside'
import type { Commit, Deployment, Env, Vitals } from '../model/api'
import { goingWords, toGo, upNow } from '../model/begin'
import { asksYes, type Review } from '../model/up'
import { isGoing, type Ready } from '../model/versions'
import { and, failedTitle, firstComes, many, why } from '../model/words'
import { commitsAsk, deploymentAsk, FN, planAsk, useRead, useStream, vitalsAsk, type World } from '../store'
import { column, FrameView } from './frame'
import { HoldOr } from './give'
import { Lack } from './lack'
import { Heading, room, Small } from './parts'
import { openDeploy } from './version'

/** Its first version can be sent from here: it follows a branch, and nothing serves. */
export const begins = (env: Env, world: World): boolean =>
  !env.current && env.status === 'active' && !!env.branch && env.trigger === 'push' && world.can(FN.write)

export interface First {
  world: World
  env: Accessor<Env>
  /** The commit it goes online with: what its branch has now, or what is on its way. */
  commit: Accessor<Commit | null>
  /** No commit there is, or none could be read. */
  none: Accessor<string | null>
  review: Accessor<Review | null>
  unread: Accessor<Error | null>
  /** Its first version, once there is one. */
  version: Accessor<Deployment | null>
  going: Accessor<boolean>
  up: Accessor<ReadonlySet<string>>
}

export function useFirst(world: World, env: Accessor<Env>): First {
  const listed = () => env().current ?? env().latest
  const going = createMemo(() => isGoing(listed()))
  const kept = useRead<Deployment>(() => {
    const d = listed()
    return d ? deploymentAsk(env(), d.id, going()) : null
  })
  const version = createMemo(() => {
    const [one, all] = [kept().value, listed()]
    return one && all && isGoing(one) && !isGoing(all) ? all : (one ?? all)
  })
  const vitals = useRead<Vitals>(() => (going() ? vitalsAsk(env()) : null))
  useStream(
    () => (going() ? env() : undefined),
    () => (going() ? (listed()?.id ?? null) : null),
  )
  const commits = useRead<readonly Commit[]>(() => commitsAsk(env()))
  const commit = createMemo((): Commit | null => {
    const [all, sha] = [commits().value ?? [], version()?.sha]
    return (sha && all.find((c) => c.sha === sha)) || all[0] || null
  })
  const plan = useRead<Review | null>(() => {
    const c = commit()
    return c ? planAsk(env(), c.sha) : null
  })
  const review = () => plan().value ?? null
  return {
    world,
    env,
    commit,
    none: () =>
      commit()
        ? null
        : commits().error
          ? `The commits of ${env().branch} can’t be read now.`
          : commits().value
            ? `${env().branch} has no commit yet.`
            : null,
    review,
    unread: () => (review() ? null : (plan().error ?? null)),
    version,
    going,
    up: createMemo(() => {
      const r = review()
      return r ? upNow(r.frame, version(), vitals().value ?? null) : new Set<string>()
    }),
  }
}

/** Its parts, then what each waits for. */
export function FirstView(props: { of: First }) {
  const f = () => props.of
  const env = () => f().env()
  const fresh = () => !f().version()
  const others = createMemo(
    () =>
      f()
        .world.projects()
        .find((p) => p.id === env().projectId)
        ?.envs.filter((e) => e.id !== env().id) ?? [],
  )
  return (
    <Column gap={20} testTag="first">
      <Show when={f().going() && f().version()}>
        {(d) => (
          <Text role="heading" testTag="going-words">
            {goingWords(d())}
          </Text>
        )}
      </Show>
      <Show
        when={f().review()}
        fallback={
          <Show
            when={f().none() ?? (f().unread() ? `What it is made of can’t be read: ${why(f().unread())}.` : null)}
            fallback={<Spinner />}
          >
            {(text) => (
              <Text tone="secondary" testTag="first-unread">
                {text()}
              </Text>
            )}
          </Show>
        }
      >
        {(r) => (
          <Column gap={room() === 'phone' ? 20 : 32} width={column()}>
            <FrameView of={r().frame} up={f().up()} />
            <Column gap={20} visible={fresh()}>
              <Show when={fresh()}>
                <Show when={r().lacks.length}>
                  <Column gap={16} testTag="lacks">
                    <Heading title="IT WAITS FOR" />
                    <For each={r().lacks.map((l) => l.name)}>
                      {(name) => (
                        <Lack
                          name={name}
                          readers={r().lacks.find((l) => l.name === name)?.readers ?? []}
                          to={env()}
                          envs={others()}
                          world={f().world}
                          wide={room() !== 'phone'}
                        />
                      )}
                    </For>
                  </Column>
                </Show>
                <For each={r().blocks}>
                  {(text) => (
                    <Text tone="attention" testTag="first-blocked">
                      {text}
                    </Text>
                  )}
                </For>
                <Show when={!r().lacks.length && asksYes(r()).length}>
                  <Small testTag="first-makes">{`Your yes covers this too: ${and(asksYes(r()))}.`}</Small>
                </Show>
              </Show>
            </Column>
          </Column>
        )}
      </Show>
    </Column>
  )
}

/** The one thing to do about it, and what follows. */
export function FirstFoot(props: { of: First; onSent?: (id: string) => void }) {
  const f = () => props.of
  const env = () => f().env()
  const way = (): Ready => ({
    project: f()
      .world.projects()
      .find((p) => p.id === env().projectId) as Ready['project'],
    from: env(),
    to: env(),
  })
  const sha = () => f().commit()?.sha ?? ''
  const left = () => f().review()?.lacks.length ?? 0
  const blocked = () => !!f().review()?.blocks.length
  const ready = () => !!f().review() && !left() && !blocked() && iii.env.online
  const version = () => f().version()
  /** On a phone the one thing to do is as wide as the page. */
  const wide = () => (room() === 'phone' ? 1 : undefined)
  const see = () => {
    const d = version()
    if (d) openDeploy(env(), d.id)
  }
  const text = () =>
    left()
      ? 'Stripes stand where a worker waits for a value.'
      : blocked()
        ? 'It can go online once that is put right.'
        : `The first time takes a few minutes. Every push to ${env().branch} goes online from then on.`
  return (
    <Column gap={8} weight={wide()} testTag="first-foot">
      <Show
        when={!version()}
        fallback={
          <>
            <Row gap={8} wrap>
              <Button testTag="see-version" kind={f().going() ? 'outline' : 'primary'} onPress={see}>
                {f().going()
                  ? 'See every step'
                  : version()?.status === 'needs_action'
                    ? 'See what it asks'
                    : 'See what happened'}
              </Button>
            </Row>
            <Small testTag="first-then">
              {f().going()
                ? 'You can leave. It goes on without this screen.'
                : version()?.status === 'failed'
                  ? failedTitle(version() as Deployment)
                  : ''}
            </Small>
          </>
        }
      >
        <Show
          when={mayChange(f().world, env()) && (f().review() || !(f().none() ?? f().unread()))}
          fallback={
            <Text tone="secondary" testTag={mayChange(f().world, env()) ? 'never' : 'first-not-you'}>
              {mayChange(f().world, env())
                ? firstComes(env().branch)
                : `Only an owner or an admin of the team puts ${env().name} online. Ask one of them.`}
            </Text>
          }
        >
          <Row>
            <Show
              when={left() === 0}
              fallback={
                <Button testTag="to-go" kind="primary" enabled={false} weight={wide()}>
                  {toGo(left())}
                </Button>
              }
            >
              <HoldOr
                testTag="put-online"
                weight={wide()}
                env={env()}
                primary
                enabled={ready()}
                loading={isBusy(versionKey(way().to))}
                looking={waitsFor(upKey(way(), sha()), versionKey(way().to))}
                what={[way(), sha(), f().review() as Review]}
                send={sendUp}
                onSent={(id) => id && props.onSent?.(id)}
                text="Put it online"
              />
            </Show>
          </Row>
          <Small testTag="first-then">{text()}</Small>
        </Show>
      </Show>
    </Column>
  )
}

export const onlineTitle = (env: Env, r: Review | null): string =>
  `${env.project} is online${
    r
      ? `, ${many(
          r.frame.houses.reduce((n, h) => n + h.stems.length, 0),
          'worker',
        )}`
      : ''
  }`
