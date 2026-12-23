/** The pieces the pages share. */

import {
  type Accessor,
  Button,
  Column,
  type Component,
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  For,
  Icon,
  iii,
  type JSX,
  type JsonObject,
  ListRow,
  onCleanup,
  Row,
  Sheet,
  Show,
  Spinner,
  StatusDot,
  StatusPanel,
  Text,
  Timestamp,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { silence } from './actions'
import type { Problem, Rule } from './model/api'
import { clip } from './model/error'
import { waitOf } from './model/hours'
import { type Card, near, silence as silenceOf } from './model/problems'
import { type Clock, grouped, zoneText } from './model/time'
import { aboutText, FAR, type Label, labelOf, missingText, silentLine, sinceText, UNREAD, upper } from './model/words'
import {
  card,
  cardFor,
  clock,
  gap,
  health,
  here,
  hoursError,
  isActing,
  load,
  loadError,
  now,
  OnScreen,
  reading,
  silentSince,
  stopped,
  usePlace,
  useSentinel,
} from './store'

/** A page: it follows the worker, and what is in it knows when another page covers it. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => {
  useSentinel()
  return (
    <OnScreen.Provider value={usePlace()}>
      <View params={props.params} />
    </OnScreen.Provider>
  )
}

export const isWide = (): boolean => iii.env.windowClass === 'wide'

/**
 * A small heading over a part of a page, with a few words at its end. Rows go
 * from edge to edge, with the room the host gives them; the rest keeps 16.
 */
export function Section(props: {
  title: string
  aside?: string | null
  /** In place of the words: a badge. */
  end?: JSX.Element
  /** What is under it is rows. */
  rows?: boolean
  testTag?: string
  children?: JSX.Element
}) {
  return (
    <Column gap={8} testTag={props.testTag}>
      <Row gap={12} align="center" padding={[0, 16]}>
        <Text role="micro" tone="muted" maxLines={1} weight={1} testTag={props.testTag && `${props.testTag}-title`}>
          {props.title}
        </Text>
        <Text
          role="small"
          tone="muted"
          maxLines={1}
          visible={!!props.aside}
          testTag={props.testTag && `${props.testTag}-aside`}
        >
          {props.aside ?? ''}
        </Text>
        {props.end}
      </Row>
      <Column gap={8} padding={props.rows ? 0 : [0, 16]}>
        {props.children}
      </Column>
    </Column>
  )
}

/** How much of a long list is drawn, and each time more of it is asked for. */
const SOME_ROWS = 20

/**
 * What is under the first of a page: drawn in a step of its own, right after
 * it. On a slow phone both in one would be close to the time a script has.
 */
export function Later(props: { children: JSX.Element }) {
  const [now, setNow] = createSignal(false)
  const timer = setTimeout(() => setNow(true), 0)
  onCleanup(() => clearTimeout(timer))
  return <Show when={now()}>{props.children}</Show>
}

/** How long a button is held after what it is about became another by itself. */
const HELD = 800

/**
 * Whether what is shown is what the person has had in front of them: false for
 * a moment after it became another one without them (`chosen` is what they
 * asked for), so that a press meant for the one before does nothing.
 */
export function useSteady(id: Accessor<string>, chosen?: Accessor<string | null>): Accessor<boolean> {
  const [steady, setSteady] = createSignal(true)
  const one = createMemo(id)
  // What comes with the first reading takes nobody's place.
  let was: string | null = null
  createEffect(() => {
    const is = one()
    if (!reading()) return
    if (was === null) was = is
    if (is === was) return
    was = is
    if (is === untrack(() => chosen?.() ?? null)) return setSteady(true)
    setSteady(false)
    const timer = setTimeout(() => setSteady(true), HELD)
    onCleanup(() => clearTimeout(timer))
  })
  return steady
}

/**
 * The one shown of a few, while the person asks for none: the first, and it
 * stays when a new reading ranks another before it.
 */
export function useHeld(ids: Accessor<readonly string[]>, chosen: Accessor<string | null>): Accessor<string> {
  return createMemo<string>((was) => {
    const all = ids()
    const want = chosen()
    if (want && all.includes(want)) return want
    return was && all.includes(was) ? was : (all[0] ?? '')
  }, '')
}

/**
 * The order of what has buttons in it: while it is on screen, the first
 * `drawn` keep their places, and one that ranks before them comes after.
 * Once it was out of sight, the order is the one given.
 */
export function usePlaces(ids: Accessor<readonly string[]>, drawn: Accessor<number>): Accessor<readonly string[]> {
  const onScreen = useContext(OnScreen)
  return createMemo<readonly string[]>((before) => {
    const all = ids()
    if (!iii.env.visible || !onScreen()) return all
    const has = new Set(all)
    const kept = before.slice(0, untrack(drawn)).filter((id) => has.has(id))
    const placed = new Set(kept)
    return [...kept, ...all.filter((id) => !placed.has(id))]
  }, [])
}

/**
 * The rows of a list. A row stays while what it is of does: a new reading
 * changes what is in it, not the row, and a button held does not lose the
 * finger. Of a long list the first are drawn, and more when asked: all at
 * once is more work than the app gives a script in one go.
 */
export function Many<T>(props: {
  of: readonly T[]
  id: (one: T) => string
  /** One that has to be among those drawn. */
  keep?: string | null
  /** How many at a time: fewer of what is more than a row. */
  some?: number
  /** There are buttons in the rows: those drawn keep their places while they are on screen. */
  still?: boolean
  testTag: string
  children: (one: Accessor<T>) => JSX.Element
}) {
  const some = () => props.some ?? SOME_ROWS
  const [asked, setAsked] = createSignal(0)
  const byId = createMemo(() => new Map(props.of.map((one) => [props.id(one), one])))
  const given = createMemo(() => [...byId().keys()])
  const ids = props.still ? usePlaces(given, () => Math.max(some(), asked())) : given
  const shown = (): number => Math.max(some(), asked(), props.keep ? ids().indexOf(props.keep) + 1 : 0)
  const left = () => ids().length - shown()
  return (
    <>
      <For each={ids().slice(0, shown())}>
        {(id) => props.children(createMemo<T>((before) => byId().get(id) ?? (before as T)))}
      </For>
      <Show when={left() > 0}>
        <Row padding={[8, 16]}>
          <Button
            testTag={`${props.testTag}-more`}
            kind="outline"
            small
            weight={1}
            onPress={() => setAsked(shown() + some())}
          >
            {left() > some() ? `Show ${some()} more of ${left()}` : `Show ${left()} more`}
          </Button>
        </Row>
      </Show>
    </>
  )
}

/** Letters of a text drawn at first, and how many more each time it is asked for. */
const LETTERS = 3_000
const MORE_LETTERS = 12_000

/** A text somebody else wrote, of any length: its beginning, and more when asked. */
export function Long(props: { text: string; testTag: string; children: (text: Accessor<string>) => JSX.Element }) {
  const [asked, setAsked] = createSignal(LETTERS)
  const left = () => props.text.length - asked()
  return (
    <>
      {props.children(() => clip(props.text, asked()))}
      <Show when={left() > 0}>
        <Button testTag={`${props.testTag}-more`} kind="outline" small onPress={() => setAsked(asked() + MORE_LETTERS)}>
          {`Show more: ${grouped(left())} letters are left`}
        </Button>
      </Show>
    </>
  )
}

/** What may be missing of the hours above, which begin at `from`: of any worker, or of the one they are of. */
export function Gap(props: { from: number; worker?: string }) {
  return (
    <Text testTag="gap" role="small" tone="muted" visible={!!gap(props.from, props.worker)}>
      {gap(props.from, props.worker) ?? ''}
    </Text>
  )
}

/** The clock every time on the screen is read on. */
export const zoneLine = (c: Clock): string => (c.timezone === 'UTC' ? 'UTC' : `${zoneText(c.timezone)} time`)

/** Before there is anything to show: reading, or why not. */
export function Waiting(props: { what: string; error?: string; retry?: () => void }) {
  const said = () => props.error || loadError()
  return (
    <Show when={said()} fallback={<Spinner testTag="loading" padding={32} />}>
      {(message: Accessor<string>) => (
        <EmptyState
          testTag="error"
          icon="radar"
          title={`Couldn’t read ${props.what}`}
          description={message()}
          actions={
            <Button
              testTag="retry"
              small
              enabled={iii.env.online}
              onPress={() => (props.retry ? props.retry() : void load())}
            >
              Retry
            </Button>
          }
        />
      )}
    </Show>
  )
}

/** The digits of the clock a page opens with; an app that does not know the size draws them as its main sentence. */
export const digits = (): number => (isWide() ? 96 : 70)

/** What is wrong with what is on screen, over a page that still works. */
export function Notice() {
  const said = () => {
    if (!reading()) return null
    const h = health()
    const since = stopped()
    if (h && since !== null) {
      const missing = missingText(h, clock(), now())
      return {
        headline: `Not reading since ${sinceText(clock(), since, now())}`,
        detail:
          silentSince() !== null
            ? 'The sentinel worker does not answer. What fails now is not here.'
            : `The queue worker does not answer. What fails is read once it is back${missing.length ? `: ${missing.join(', ')}` : ''}.`,
      }
    }
    if (loadError()) return { headline: 'This may be out of date', detail: loadError() }
    if (h?.problem) return { headline: 'Its configuration was refused', detail: h.problem }
    if (h && !h.on) {
      return {
        headline: 'It is not watching',
        detail: 'New errors are not read until it is on and has traces or logs to read.',
      }
    }
    if (h?.pausedUntil && h.pausedUntil > now()) {
      return {
        headline: 'It stopped reading for a moment',
        detail: 'Too many errors came at once. It goes on by itself.',
      }
    }
    if (h?.cleaning) {
      return {
        headline: 'Cleaning up what is stored',
        detail: 'New errors wait for it, ten minutes at most.',
      }
    }
    if (h && h.waiting >= FAR) {
      return {
        headline: `${grouped(h.waiting)} still to read`,
        detail: 'Errors came faster than it reads them. The newest are not here yet.',
      }
    }
    if (hoursError()) return { headline: 'The hours are missing', detail: upper(hoursError()) }
    return null
  }
  return (
    <Show when={said()}>
      {(s: Accessor<{ headline: string; detail: string }>) => (
        <Column padding={[8, 16]}>
          <StatusPanel testTag="notice" variant="warn" headline={s().headline} detail={s().detail} />
        </Column>
      )}
    </Show>
  )
}

/** The dot or the icon of where a problem stands. */
export function Mark(props: { label: Label }) {
  const dot = () => (props.label.tone === 'danger' ? 'alert' : props.label.tone === 'warning' ? 'warn' : 'ink')
  return (
    <Show when={props.label.icon} fallback={<StatusDot tone={dot()} pulse={props.label.tone === 'danger'} />}>
      {(icon: Accessor<string>) => <Icon name={icon()} size={16} tone={props.label.tone} />}
    </Show>
  )
}

/** Where a problem stands, in a word and why. */
export function Standing(props: { card: Card; end?: JSX.Element }) {
  const label = createMemo(() => labelOf(props.card, clock(), now()))
  return (
    <Row gap={8} align="center">
      <Mark label={label()} />
      <Text role="smallStrong" tone={label().tone} maxLines={1}>
        {label().word}
      </Text>
      <Text role="small" tone="secondary" maxLines={1} weight={1}>
        {label().detail}
      </Text>
      {props.end}
    </Row>
  )
}

/** `mailer · one every 9 min, the last one 4 min ago`: what moves is the host's. */
export function LastOne(props: { card: Card; line: string }) {
  return (
    <Show
      when={props.card.going}
      fallback={
        <Text role="small" tone="secondary" maxLines={3}>
          {props.line}
        </Text>
      }
    >
      <Row gap={4} wrap>
        <Text role="small" tone="secondary">
          {`${props.line}, the last one`}
        </Text>
        <Timestamp at={here(props.card.problem.last)} style="relative" role="small" tone="secondary" />
      </Row>
    </Show>
  )
}

// ── Silence, in three choices ───────────────────────────────────────────────

/** How many more errors a silence lasts, when it is not chosen. */
const SOME = 50

export function choices(c: Card): { rule: Rule; label: string; say: string; tag: string }[] {
  const p = c.problem
  const wait = waitOf(p, c.stretch, now())
  const all: { rule: Rule; label: string; say: string; tag: string }[] = [
    {
      rule: { kind: 'occurrences', count: SOME },
      label: `It happens ${SOME} more times`,
      say: wait === null ? 'Too few to say when that is' : `${aboutText(wait * SOME)}, at its pace`,
      tag: 'some',
    },
  ]
  // Without a version there is nothing a new one would differ from.
  if (p.version) {
    all.push({
      rule: { kind: 'version_change' },
      label: `A new version of ${p.worker} runs`,
      say: `Now it is ${p.version}`,
      tag: 'version',
    })
  }
  all.push({
    rule: { kind: 'forever' },
    label: 'For good',
    say: 'You can still find it under Silenced',
    tag: 'forever',
  })
  return all
}

/** The sheet with the three ways to keep a problem quiet. */
export function SilenceSheet(props: { of: Problem | null; onClose: () => void }) {
  const it = () => (props.of ? (card(props.of.id) ?? cardFor(props.of)) : null)
  const pick = async (p: Problem, rule: Rule) => {
    if (await silence(p, rule)) props.onClose()
  }
  return (
    <Sheet testTag="silence-sheet" open={!!props.of} title="Silence it until" onDismiss={props.onClose}>
      <Show when={it()}>
        {(c: Accessor<Card>) => (
          <Column padding={[0, 0, 12, 0]}>
            <Text role="small" tone="muted" padding={[0, 0, 8, 0]}>
              {`${c().problem.title}. ${c().ignored ? upper(UNREAD) : 'It is still counted'}.`}
            </Text>
            {choices(c()).map((way) => (
              <ListRow
                testTag={`silence-${way.tag}`}
                title={way.label}
                subtitle={way.say}
                enabled={!isActing(c().problem.id)}
                onPress={() => void pick(c().problem, way.rule)}
              />
            ))}
          </Column>
        )}
      </Show>
    </Sheet>
  )
}

/** `43 of 50`, and whether that is close to its end; nothing for one that nobody counts any more. */
export function silentCount(c: Card): { text: string; close: boolean } {
  const p = c.problem
  if (c.ignored) return { text: '', close: false }
  const s = silenceOf(p)
  if (s) return { text: `${s.done} of ${s.of}`, close: near(p) > 0.8 }
  const since = Math.max(0, p.count - (p.from?.count ?? 0))
  return { text: String(since).replace(/\B(?=(\d{3})+$)/g, ','), close: false }
}

export { silentLine }
