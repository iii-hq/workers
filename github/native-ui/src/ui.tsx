/** The pieces the pages share. */

import {
  type Accessor,
  Avatar,
  Badge,
  Button,
  Column,
  type Component,
  createMemo,
  createSignal,
  type DotTone,
  EmptyState,
  For,
  type Hue,
  iii,
  type JSX,
  type JsonObject,
  Row,
  Show,
  Spinner,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import type { Label, Pending, Person, Problem, Told } from './model/api'
import { fitting, ROOM } from './model/much'
import { failureText, hueOf, nameOf, nothing } from './model/say'
import { OnScreen, type Reading, settings, usePlace } from './store'

/** A page of the app: what is in it knows when another page covers it. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => (
  <OnScreen.Provider value={usePlace()}>
    <View params={props.params} />
  </OnScreen.Provider>
)

export const isWide = (): boolean => iii.env.windowClass === 'wide'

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
  /** At least this many, whatever they weigh. */
  least?: number
  children: (one: Accessor<T>) => JSX.Element
}) {
  const [room, setRoom] = createSignal(ROOM)
  const n = createMemo(() => Math.max(props.least ?? 1, fitting(props.each, props.weigh, room())))
  return (
    <>
      <Keyed each={props.each.slice(0, n())} by={props.by}>
        {props.children}
      </Keyed>
      <Show when={n() < props.each.length}>
        <Button testTag="more-of-it" kind="outline" small onPress={() => setRoom(room() + ROOM)}>
          {`Show more, ${props.each.length - n()} left`}
        </Button>
      </Show>
    </>
  )
}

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

/** Why there is nothing to show, and what helps. */
export function Trouble(props: { problem: Problem; retry?: () => void; testTag?: string }) {
  const said = () => failureText(props.problem.code, props.problem.message)
  return (
    <EmptyState
      testTag={props.testTag ?? 'error'}
      icon="circle-alert"
      title={said().title}
      description={said().detail}
      actions={
        <Button testTag="retry" small visible={!!props.retry} enabled={iii.env.online} onPress={() => props.retry?.()}>
          Try again
        </Button>
      }
    />
  )
}

/** Before there is anything: reading, or why not. */
export function Waiting(props: { of: Reading<unknown> }) {
  return (
    <Show when={props.of.error()} fallback={<Spinner testTag="loading" padding={32} alignSelf="center" />}>
      {(problem: Accessor<Problem>) => <Trouble problem={problem()} retry={() => void props.of.load(true)} />}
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
  nothing(of.value() ?? { leftOut: 0, problems: [] }, oldness(of), !!settings().repos?.length)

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
