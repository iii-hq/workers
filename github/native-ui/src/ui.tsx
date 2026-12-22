/** The pieces the pages share. */

import {
  type Accessor,
  Avatar,
  Badge,
  Button,
  Column,
  type Component,
  type DotTone,
  EmptyState,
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
import type { Label, Person, Problem, Told } from './model/api'
import { failureText, hueOf, nameOf } from './model/say'
import { OnScreen, type Reading, usePlace } from './store'

/** A page of the app: what is in it knows when another page covers it. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => (
  <OnScreen.Provider value={usePlace()}>
    <View params={props.params} />
  </OnScreen.Provider>
)

export const isWide = (): boolean => iii.env.windowClass === 'wide'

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
        <Text role="smallStrong" tone="muted" maxLines={1} weight={1}>
          {props.title}
        </Text>
        <Text role="small" tone="faint" maxLines={1} visible={!!props.aside}>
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
  const problem = () => props.of.value()?.late ?? (props.of.value() ? props.of.error() : null)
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
