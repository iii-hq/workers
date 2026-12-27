/** The pieces the pages share. */

import {
  type Accessor,
  Button,
  Column,
  type Component,
  Countdown,
  createSignal,
  EmptyState,
  type Hue,
  iii,
  type JSX,
  type JsonObject,
  Row,
  Show,
  Spinner,
  StatusPanel,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { canSkip, skip, undoSkip } from './actions'
import type { Schedule } from './model/api'
import { skipOf } from './model/fires'
import { type Clock, daysAway, whenText, zoneText } from './model/time'
import { canSave, listing, load, loadError, now, OnScreen, useCron, usePlace } from './store'

/** A page of the app: it follows the worker, and what is in it knows when another page covers it. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => {
  useCron()
  return (
    <OnScreen.Provider value={usePlace()}>
      <View params={props.params} />
    </OnScreen.Provider>
  )
}

/** A small heading over a part of a page, with a few words at its end. */
export function Section(props: {
  title: string
  aside?: string | null
  /** The aside is code, an expression: in the code face. */
  code?: boolean
  testTag?: string
  children?: JSX.Element
}) {
  return (
    <Column gap={8} testTag={props.testTag}>
      <Row gap={12} align="center">
        <Text role="micro" tone="muted" maxLines={1} testTag={props.testTag && `${props.testTag}-title`}>
          {props.title}
        </Text>
        {/* The heading stays whole: the words at the end give way. */}
        <Text
          role={props.code ? 'codeSmall' : 'small'}
          tone="muted"
          maxLines={1}
          weight={1}
          align="end"
          visible={!!props.aside}
          testTag={props.testTag && `${props.testTag}-aside`}
        >
          {props.aside ?? ''}
        </Text>
      </Row>
      {props.children}
    </Column>
  )
}

/** A name and its value, one under the other in a list of them. */
export function Fact(props: { name: string; value: string; mono?: boolean; testTag?: string }) {
  return (
    <Row gap={12} align="start" testTag={props.testTag} padding={[6, 0]}>
      <Text tone="muted" width={92}>
        {props.name}
      </Text>
      <Text weight={1} role={props.mono ? 'code' : 'body'} selectable maxLines={12}>
        {props.value}
      </Text>
    </Row>
  )
}

/** The moment of a fire: a time when it is today, else the day too. */
export function Moment(props: { at: number; clock: Clock; tone?: 'default' | 'muted'; end?: boolean }) {
  return (
    <Show
      when={daysAway(props.clock, props.at, now()) === 0}
      fallback={
        <Text role="code" tone={props.tone} maxLines={1} weight={props.end ? 1 : 0} align={props.end ? 'end' : 'start'}>
          {whenText(props.clock, props.at, now())}
        </Text>
      }
    >
      <Timestamp at={props.at} style="time" role="code" tone={props.tone} />
    </Show>
  )
}

/** The clock every time on the screen is read on. */
export const zoneLine = (clock: Clock): string =>
  clock.timezone === 'UTC' ? 'UTC' : `${zoneText(clock.timezone)} time`

/** Before there is anything to show: reading, or why not. */
export function Waiting(props: { what: string }) {
  return (
    <Show when={loadError()} fallback={<Spinner testTag="loading" padding={32} />}>
      {(message: Accessor<string>) => (
        <EmptyState
          testTag="error"
          icon="clock"
          title={`Couldn’t read ${props.what}`}
          description={message()}
          actions={
            <Button testTag="retry" small enabled={iii.env.online} onPress={() => void load()}>
              Retry
            </Button>
          }
        />
      )}
    </Show>
  )
}

/** What is wrong with the store, over a page that still works without it. */
export function StoreNotice() {
  const said = () => {
    const l = listing()
    if (!l) return null
    if (loadError()) return { headline: 'This may be out of date', detail: loadError() }
    if (l.store === 'starting') {
      return { headline: 'The saved schedules are not here yet', detail: 'The state worker has not answered.' }
    }
    if (l.store === 'none' && l.schedules.some((s) => s.saved)) {
      return {
        headline: 'Saved schedules are stopped',
        detail: 'This engine has no state worker, where they are kept: they run again when it is back.',
      }
    }
    if (l.store === 'ready' && l.durable === false && l.schedules.some((s) => s.saved)) {
      return {
        headline: 'Saved in memory only',
        detail: 'The state worker here keeps nothing on disk: these schedules are gone when it stops.',
      }
    }
    return null
  }
  return (
    <Show when={said()}>
      {(s: Accessor<{ headline: string; detail: string }>) => (
        <StatusPanel testTag="notice" variant="warn" headline={s().headline} detail={s().detail} padding={[8, 12]} />
      )}
    </Show>
  )
}

/**
 * Why one that was asked for is not in the listing: it is gone only when the
 * saved ones were read. null: it is gone.
 */
export function notHereYet(): string | null {
  const store = listing()?.store
  if (store === 'starting') return 'The saved schedules are not here yet'
  if (store === 'none') return 'Saved schedules are kept in the state worker, and this engine has none'
  return null
}

/** Why a new schedule can't be saved now, or null. */
export function cantSave(): string | null {
  if (canSave()) return null
  if (!iii.env.online) return 'The engine is not connected.'
  const store = listing()?.store
  if (store === 'starting') return 'The state worker has not answered yet: schedules are kept in it.'
  if (store === 'none') return 'Schedules are kept in the state worker, and this engine has none. Add it to save one.'
  return 'Reading the schedules.'
}

/** Keeps the next run from happening, or lets it happen after all. */
export function SkipButton(props: { schedule: Schedule; testTag: string; whole?: boolean; large?: boolean }) {
  const skipped = () => skipOf(props.schedule, now())
  const next = () => canSkip(props.schedule)
  const [busy, setBusy] = createSignal(false)
  const press = async () => {
    const [of, at] = [skipped(), next()]
    if (busy()) return
    setBusy(true)
    try {
      if (of) await undoSkip(props.schedule, of.at)
      else if (at !== null) await skip(props.schedule, at)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Button
      testTag={props.testTag}
      kind="outline"
      small={!props.large}
      visible={skipped() !== null || next() !== null}
      enabled={canSave()}
      loading={busy()}
      onPress={() => void press()}
    >
      {skipped() ? 'Undo skip' : props.whole ? 'Skip the next run' : 'Skip'}
    </Button>
  )
}

/** `in 33 min`, written by the host and never stale. */
export const Until = (props: { at: number; testTag?: string }) => (
  <Countdown testTag={props.testTag} kind="text" until={props.at} role="codeSmall" tone="muted" />
)

/** The hue of a bar or a stroke: the ink's has no name in a Chart, where null is blue. */
export const barHue = (hue: Hue | undefined): Hue => (!hue || hue === 'none' ? 'blue' : hue)

export const isWide = (): boolean => iii.env.windowClass === 'wide'

export const originText = (s: Schedule): string =>
  s.origin === 'code'
    ? 'Set in the worker’s code: change it there.'
    : 'A chat asked for this one: change it or stop it from the chat.'
