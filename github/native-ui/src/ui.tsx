/** The pieces the pages share. */

import {
  type Accessor,
  Avatar,
  Badge,
  Button,
  type ButtonProps,
  Column,
  type Component,
  createEffect,
  createMemo,
  createSignal,
  type DotTone,
  EmptyState,
  For,
  type Hue,
  iii,
  type JSX,
  type JsonObject,
  onCleanup,
  Row,
  Show,
  Spinner,
  splitProps,
  Text,
  Timestamp,
  type Tone,
  untrack,
} from '@iii-dev/native-ui'
import type { Label, Pending, Person, Problem, Told } from './model/api'
import { fitting, ROOM } from './model/much'
import { ago, failureText, hueOf, nameOf, nothing } from './model/say'
import { OnScreen, type Paged, type Reading, settings, usePlace } from './store'

/** A page of the app: what is in it knows when another page covers it. `first`: the one under all others. */
export const screen = (View: Component<{ params: JsonObject }>, first?: boolean) => (props: { params: JsonObject }) => (
  <OnScreen.Provider value={usePlace(first)}>
    <View params={props.params} />
  </OnScreen.Provider>
)

export const isWide = (): boolean => iii.env.windowClass === 'wide'
/** A wide page with less than this: an open foldable, an upright tablet, a small window. */
export const under = (dp: number): boolean => iii.env.width > 0 && iii.env.width < dp

/** How long a button that took the place of another is deaf: a quick second tap was for that one. */
const DEAF = 500

/**
 * A button that decides something. It takes no tap in its first moment, nor
 * right after what it says, or whom or which commit it is `about`, changed,
 * nor while it is off: neither one that comes then nor one that was already on
 * its way.
 */
export function Act(props: ButtonProps & { about?: string }) {
  const [own, rest] = splitProps(props, ['about', 'enabled', 'onPress'])
  const now = createMemo(() => [own.about, rest.children, rest.visible, rest.loading].join(' '))
  const turn = createMemo<number>((n) => {
    now()
    return n + 1
  }, 0)
  const [heard, setHeard] = createSignal(0)
  createEffect(() => {
    const at = turn()
    const soon = setTimeout(() => setHeard(at), DEAF)
    onCleanup(() => clearTimeout(soon))
  })
  const hears = () => own.enabled !== false && heard() === turn()
  return <Button {...rest} enabled={hears()} onPress={() => hears() && own.onPress?.()} />
}

/** Whether the caller is still on screen: what ends late touches nothing that took its place. */
export function useHere(): () => boolean {
  let here = true
  onCleanup(() => {
    here = false
  })
  return () => here
}

/** Each thing of a list by its name: another reading changes it in place, with what is being written in it. */
export function Keyed<T>(props: {
  each: readonly T[]
  by: (one: T) => string
  children: (one: Accessor<T>) => JSX.Element
}) {
  const all = createMemo(() => new Map(props.each.map((one) => [props.by(one), one])))
  const names = createMemo(() => [...all().keys()])
  return (
    <For each={names()}>
      {(name) => props.children(createMemo((was: T) => all().get(name) ?? was, all().get(name) as T))}
    </For>
  )
}

/** A list in parts: what fits in a step of the script, and a button for more. */
export function Some<T>(props: {
  each: readonly T[]
  by: (one: T) => string
  weigh: (one: T) => number
  /** The index of one that has to be there: far down, the list begins a little before it. */
  at?: number
  children: (one: Accessor<T>) => JSX.Element
}) {
  const [room, setRoom] = createSignal(ROOM)
  const at = () => props.at ?? 0
  const [begin, setBegin] = createSignal(untrack(() => (at() < fitting(props.each, props.weigh) ? 0 : at() - BEFORE)))
  const from = () => Math.max(0, Math.min(begin(), at()))
  const to = createMemo(() => {
    const rest = props.each.slice(from())
    return from() + Math.max(at() - from() + 1, fitting(rest, props.weigh, room()))
  })
  return (
    <>
      <Show when={from()}>
        <Button testTag="before-it" kind="outline" small onPress={() => setBegin(from() - 5 * BEFORE)}>
          {`Show more, ${from()} before`}
        </Button>
      </Show>
      <Keyed each={props.each.slice(from(), to())} by={props.by}>
        {props.children}
      </Keyed>
      <Show when={to() < props.each.length}>
        <Button testTag="more-of-it" kind="outline" small onPress={() => setRoom(room() + ROOM)}>
          {`Show more, ${props.each.length - to()} left`}
        </Button>
      </Show>
    </>
  )
}
const BEFORE = 10

/** Agents share one color, people get theirs from the name. */
export const hueFor = (p: Person): Hue => (p.bot ? 'amber' : 'none')
export const iconFor = (p: Person) => (p.bot ? 'bot' : undefined)
export function Who(props: { who: Person; size?: number; status?: DotTone }) {
  return (
    <Avatar
      name={nameOf(props.who)}
      hue={hueFor(props.who)}
      icon={iconFor(props.who)}
      size={props.size ?? 28}
      status={props.status}
    />
  )
}

/** The tone of a sentence as the dot of an avatar: the words of a row's second line have no color. */
export const dotOf = (tone: Tone): DotTone | null =>
  tone === 'danger' ? 'alert' : tone === 'warning' ? 'warn' : tone === 'success' ? 'ok' : null

/** A small heading over a part of a page, with a few words at its end. */
export function Section(props: { title: string; aside?: string; testTag?: string; children?: JSX.Element }) {
  return (
    <Column gap={8} testTag={props.testTag}>
      <Row gap={12} align="center">
        <Text role="micro" tone="muted" maxLines={1}>
          {props.title}
        </Text>
        <Text role="small" tone="muted" maxLines={1} weight={1} align="end" visible={!!props.aside}>
          {props.aside ?? ''}
        </Text>
      </Row>
      {props.children}
    </Column>
  )
}

export const LabelBadge = (props: { label: Label }) => <Badge text={props.label.name} hue={hueOf(props.label.color)} />

/** Why there is nothing to show, and what helps. `on`: where it is on GitHub. */
export function Trouble(props: { problem: Problem; retry?: () => void; testTag?: string; on?: string }) {
  const said = () => failureText(props.problem.code, props.problem.message)
  const big = () => props.problem.code === 'too_big'
  return (
    <EmptyState
      testTag={props.testTag ?? 'error'}
      icon="circle-alert"
      title={said().title}
      description={said().detail}
      actions={
        <Show
          when={big() && props.on}
          fallback={
            <Button
              testTag="retry"
              small
              visible={!!props.retry}
              enabled={iii.env.online}
              onPress={() => props.retry?.()}
            >
              Try again
            </Button>
          }
        >
          {(url: Accessor<string>) => (
            <Button testTag="on-github" small icon="external-link" onPress={() => void iii.openUrl(url())}>
              Open on GitHub
            </Button>
          )}
        </Show>
      }
    />
  )
}

/** Before there is anything: reading, or why not. */
export function Waiting(props: { of: Reading<unknown>; on?: string }) {
  return (
    <Show when={props.of.error()} fallback={<Spinner testTag="loading" padding={32} alignSelf="center" />}>
      {(problem: Accessor<Problem>) => (
        <Trouble problem={problem()} on={props.on} retry={() => void props.of.load(true)} />
      )}
    </Show>
  )
}

/** What was read, once there is something of it. */
export function Read<T>(props: {
  of: Reading<T>
  on?: string
  children: JSX.Element | ((value: Accessor<NonNullable<T>>) => JSX.Element)
}) {
  return (
    <Show when={props.of.value()} fallback={<Waiting of={props.of} on={props.on} />}>
      {props.children as JSX.Element}
    </Show>
  )
}

/** Over something older than it should be: why, and from when it is. Nothing when all is well. */
export function LateLine(props: { of: Reading<Told> }) {
  const problem = () => oldness(props.of)
  return (
    <Show when={problem()}>
      {(p: Accessor<Problem>) => (
        <Row testTag="late" gap={6} align="center" padding={[8, 16]}>
          <Text role="small" tone="warning" maxLines={2} weight={1}>
            {`${failureText(p().code, p().message).title}. This is what was here before.`}
          </Text>
          <Timestamp at={props.of.value()?.readAt ?? null} style="relative" role="small" tone="muted" />
        </Row>
      )}
    </Show>
  )
}

/** Why the reading is not new: the worker's word for it, or how the last one failed. */
export const oldness = (of: Reading<Told>): Problem | null => of.value()?.late ?? (of.value() ? of.error() : null)
/** The words for nothing that waits, as sure as the reading lets them be. */
export const nothingWaits = (of: Reading<Pending>) =>
  of.value()?.kept && !of.error()
    ? { title: 'Nothing waited at the last look', detail: 'Reading what waits now.', sure: false }
    : nothing(of.value() ?? { leftOut: 0, problems: [], repos: [] }, oldness(of), !!settings().repos?.length)
/** Over what this device kept: from when that is, '' over what was read. */
export const keptSaid = (of: Reading<Told>): string => {
  const v = of.value()
  return v?.kept ? `from ${ago(Date.now() - (v.readAt ?? 0))}${of.busy() ? ', updating' : ''}` : ''
}

/** At the end of what waits: the ones updated before. */
export function LoadMore(props: { of: Paged }) {
  return (
    <Show when={props.of.more() || props.of.failed()}>
      <Column gap={8} padding={[12, 16, 24, 16]} align="center">
        <Show when={props.of.failed()}>
          {(p: Accessor<Problem>) => (
            <Text testTag="more-failed" role="small" tone="warning" align="center">
              {failureText(p().code, p().message).title}
            </Text>
          )}
        </Show>
        <Button
          testTag="load-more"
          kind="outline"
          small
          enabled={!props.of.loading() && iii.env.online}
          loading={props.of.loading()}
          onPress={() => props.of.loadMore()}
        >
          Load more
        </Button>
        <Text testTag="left-out" role="small" tone="muted" align="center" visible={!!props.of.value()?.leftOut}>
          {`${props.of.value()?.leftOut} older open on GitHub`}
        </Text>
      </Column>
    </Show>
  )
}

/** What GitHub kept back, in its words. */
export function KeptBack(props: { problems: Problem[] | undefined }) {
  return (
    <Show when={props.problems?.length}>
      <Column testTag="kept-back" gap={4} padding={[8, 16]}>
        <Text role="small" tone="warning">
          {`GitHub left something out. ${[...new Set(props.problems?.map((p) => p.message))].slice(0, 2).join(' ')}`}
        </Text>
      </Column>
    </Show>
  )
}
