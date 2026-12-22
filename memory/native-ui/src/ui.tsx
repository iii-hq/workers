/** The pieces the pages share. */

import {
  type Accessor,
  Button,
  Card,
  Chip,
  Column,
  type Component,
  createEffect,
  createMemo,
  createSignal,
  Diff,
  EmptyState,
  For,
  IconButton,
  iii,
  type JSX,
  type JsonObject,
  Row,
  Scroll,
  Sentence,
  Show,
  Spinner,
  StatusPanel,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { forget, reword, right } from './actions'
import type { Memory } from './model/api'
import { count, dateText, daysAway, parts, WEEKDAY_NAMES } from './model/time'
import { capital, clipped, dayTime, quote, WEEK } from './model/words'
import { load, loadError, memories, memory, moment, place, places, ready, settings, sourceOf, useMemory } from './store'

export const isWide = (): boolean => iii.env.windowClass === 'wide' && !(iii.env.width > 0 && iii.env.width < WIDE)
/** Under it, a wide window takes the phone's screens, in a column. */
const WIDE = 900

/** What is read, no wider than a line can be. */
export function Measure(props: { children?: JSX.Element }) {
  return (
    <Row justify="center">
      <Column weight={isWide() ? 0 : 1} width={isWide() ? 640 : undefined}>
        {props.children}
      </Column>
    </Row>
  )
}

/** A page's own scroll, in a column a line can be read in. */
export function Body(props: { testTag: string; children?: JSX.Element }) {
  return (
    <Scroll weight={1} testTag={props.testTag}>
      <Measure>{props.children}</Measure>
    </Scroll>
  )
}

/** A page of the app: it follows the worker while it is open. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => {
  useMemory()
  return <View params={props.params} />
}

/** A small heading over a part of a page, with a few words at its end. */
export function Heading(props: { text: string; aside?: string | null; testTag?: string }) {
  return (
    <Row gap={12} align="center" testTag={props.testTag}>
      {/* The heading stays whole: the words at the end give way. */}
      <Text role="micro" tone="muted" maxLines={1} text={props.text.toUpperCase()} />
      <Text role="small" tone="muted" maxLines={1} weight={1} align="end" text={props.aside ?? ''} />
    </Row>
  )
}

/** Before there is anything to show: reading, or why not. */
export function Waiting() {
  return (
    <Show when={loadError()} fallback={<Spinner testTag="loading" padding={32} />}>
      {(message: Accessor<string>) => (
        <EmptyState
          testTag="error"
          icon="brain"
          title="Couldn’t read the memory"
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

/** Rows drawn at first, and with each More; and letters: long ones make a shorter page. */
export const ROWS = 40
const LETTERS = 8000
const LEAST = 8
/** How many of the first `most` rows are drawn. */
export function drawn(all: readonly { text: string }[], most: number): number {
  const some = Math.min(all.length, most)
  let room = (LETTERS * most) / ROWS
  for (let i = 0; i < some; i++) {
    room -= all[i].text.length
    if (room < 0) return Math.min(some, Math.max(LEAST, i))
  }
  return some
}

/** How many of what it knows is not on this screen, when there is too much of it to read. */
export function Unread(props: { count: number; visible?: boolean }) {
  return (
    <Text
      testTag="unread"
      role="small"
      tone="muted"
      padding={16}
      visible={props.count > 0 && props.visible !== false}
      text={`${count(props.count, 'older one is', 'older ones are')} not read here.`}
    />
  )
}

/** What was read before is still here, and may be old. */
export function Notice() {
  return (
    <Show when={ready() && loadError()}>
      {(message: Accessor<string>) => (
        <StatusPanel
          testTag="notice"
          variant="warn"
          headline="This may be out of date"
          detail={message()}
          padding={[8, 12]}
        />
      )}
    </Show>
  )
}

/** The memory of a row, by its key: what it was last while the row goes away. */
export const useKept = (key: () => string): Accessor<Memory | null> =>
  createMemo<Memory | null>((last) => memory(key()) ?? last, null)

/** Which memory of a page is open under the finger, and whether its words are being changed. */
export interface Opened {
  /** The person said it is right, or forgot it: this one is done. */
  settled: (m: Memory, right: boolean) => void
  is: (m: Memory | null) => boolean
  editing: () => boolean
  toggle: (m: Memory) => void
  show: (m: Memory) => void
  edit: (m: Memory) => void
  leave: () => void
  close: () => void
}

export function useOpened(first = '', settled?: (m: Memory, right: boolean) => void): Opened {
  const [key, setKey] = createSignal(first)
  const [editing, setEditing] = createSignal(false)
  const is = (m: Memory | null) => m !== null && key() !== '' && (key() === m.key || memory(key())?.key === m.key)
  const set = (to: string, edit = false) => {
    setKey(to)
    setEditing(edit)
  }
  return {
    settled: (m, right) => (settled ? settled(m, right) : set('')),
    is,
    editing,
    toggle: (m) => set(is(m) ? '' : m.key),
    show: (m) => set(m.key),
    edit: (m) => set(m.key, true),
    leave: () => setEditing(false),
    close: () => set(''),
  }
}

/** What a memory an agent wrote says of where it came from. */
export const NOTED = 'Nobody said it. An agent wrote it down while it worked.'

/** Where a memory came from: what was said, by whom, when and in which conversation. */
export function Heard(props: { memory: Memory }) {
  const source = () => sourceOf(props.memory)
  const title = () => props.memory.title ?? source()?.title ?? null
  const said = createMemo(() => {
    const s = source()
    return s && !props.memory.agent ? quote(s, props.memory.text) : null
  })
  const line = () => {
    const m = props.memory
    if (m.agent) return NOTED
    if (!m.session) return 'You told it yourself.'
    const s = source()
    if (!s) return 'Reading where it came from…'
    const words = said()
    if (words) return `“${clipped(words)}”`
    if (s.missing === 'edited') return 'Its words were changed since, so the sentence it came from is not certain.'
    if (s.missing === 'session_not_found') return 'The conversation it came from was deleted.'
    return 'It comes from what you said.'
  }
  return (
    <Column gap={2}>
      <Text testTag={`heard:${props.memory.key}`} tone={said() ? 'secondary' : 'muted'}>
        {line()}
      </Text>
      <Text role="small" tone="muted">
        {capital(`${said() ? 'You, ' : ''}${origin(props.memory)}${title() ? `, in “${title()}”` : ''}`)}
      </Text>
    </Column>
  )
}

/** When the conversation it came from taught it: said more than once, that was the first time. */
export const learntAt = (m: Memory): number => (m.said > 1 ? m.first : m.last)
const origin = (m: Memory): string => dayTime(moment(), learntAt(m))

/** The three things to do with a memory under the finger. */
export function Decide(props: { memory: Memory; opened: Opened; all?: () => void; children?: JSX.Element }) {
  const key = () => props.memory.key
  /** Its row may be gone by the time the worker answers: what is needed after is read before. */
  const decide = async (act: (m: Memory) => Promise<unknown>, right: boolean) => {
    const { memory: m, opened } = props
    if (await act(m)) opened.settled(m, right)
  }
  return (
    <Row gap={8} wrap align="center">
      {props.children}
      <Busy testTag={`right:${key()}`} kind="primary" act={() => decide(right, true)}>
        That’s right
      </Busy>
      <Button
        testTag={`change:${key()}`}
        kind="outline"
        small
        enabled={iii.env.online}
        onPress={() => props.opened.edit(props.memory)}
      >
        Change
      </Button>
      <Busy testTag={`forget:${key()}`} kind="outline" act={() => decide(forget, false)}>
        Forget
      </Busy>
      <IconButton
        testTag={`all:${key()}`}
        icon="chevron-right"
        label="All of it"
        visible={!!props.all}
        onPress={() => props.all?.()}
      />
    </Row>
  )
}

/** A button of something the worker does: one tap is one write. */
export function Busy(props: {
  testTag: string
  kind: 'primary' | 'outline' | 'ghost' | 'destructive'
  act: () => Promise<unknown>
  large?: boolean
  visible?: boolean
  enabled?: boolean
  weight?: number
  children?: JSX.Element
}) {
  const [busy, setBusy] = createSignal(false)
  const press = async () => {
    if (busy()) return
    setBusy(true)
    try {
      await props.act()
    } finally {
      setBusy(false)
    }
  }
  return (
    <Button
      testTag={props.testTag}
      kind={props.kind}
      small={!props.large}
      visible={props.visible}
      weight={props.weight}
      enabled={iii.env.online && props.enabled !== false}
      loading={busy()}
      onPress={() => void press()}
    >
      {props.children}
    </Button>
  )
}

/** The words of a memory being changed, and what that changes. `foot` gets the buttons when a page has its own place for them. */
export function useDraft(of: () => Memory | null, done: () => void) {
  const [text, setText] = createSignal(of()?.text ?? '')
  const clean = () => text().trim() === (of()?.text ?? '') || text().trim().length < 3
  const save = async () => {
    const m = of()
    if (m && !clean() && (await reword(m, text().trim()))) done()
  }
  return { text, setText, clean, save }
}

/** Changing the words in place: the field, what changes, and Save. */
export function Rewording(props: { memory: Memory; opened: Opened }) {
  const draft = useDraft(
    () => props.memory,
    () => props.opened.leave(),
  )
  return (
    <Column gap={10}>
      <TextField
        testTag="draft"
        lines={2}
        autofocus
        value={draft.text()}
        onChange={draft.setText}
        placeholder="The new words"
      />
      <Diff
        testTag="draft-diff"
        kind="words"
        visible={!draft.clean()}
        before={props.memory.text}
        after={draft.text().trim()}
      />
      <Row gap={8}>
        <Busy testTag="save" kind="primary" enabled={!draft.clean()} act={draft.save}>
          Save
        </Busy>
        <Button testTag="leave" kind="outline" small onPress={props.opened.leave}>
          Leave it
        </Button>
      </Row>
    </Column>
  )
}

/** What opens under a memory: where it came from, and what to do with it. */
export function Open(props: { memory: Memory; opened: Opened; all?: () => void; children?: JSX.Element }) {
  return (
    <Column gap={12} padding={[4, 0, 0, 0]} testTag={`open:${props.memory.key}`}>
      <Heard memory={props.memory} />
      <Show
        when={props.opened.editing()}
        fallback={
          <Decide memory={props.memory} opened={props.opened} all={props.all}>
            {props.children}
          </Decide>
        }
      >
        <Rewording memory={props.memory} opened={props.opened} />
      </Show>
    </Column>
  )
}

export const openPage = (m: { bank: string; id: string }, more: JsonObject = {}): void => {
  void iii.nav.push('memory', { bank: m.bank, id: m.id, ...more })
}

// ── How a memory is told, as a sentence with gaps ───────────────────────────

export type Gap = 'when' | 'where' | 'end'

/** How a memory is told, or will be. */
export interface HowTold {
  pinned: boolean
  bank: string
  /** When chats stop being told it, epoch ms; null: when a person says so. */
  until: number | null
  /** Its words name a ticket, a pull request or a commit: it always ends. */
  names: boolean
}

export function Telling(props: {
  how: HowTold
  onWhen: (pinned: boolean) => unknown
  onWhere: (bank: string) => unknown
  /** `week`: for a week from now; else until a person says otherwise. */
  onEnd: (week: boolean) => unknown
  /** What makes it come up, for the words under the first gap. */
  words?: readonly string[]
  enabled?: boolean
}) {
  const [gap, setGap] = createSignal<Gap | null>(null)
  const active = (): Gap | null => (gap() === 'end' && props.how.pinned ? null : gap())
  const day = (at: number) => {
    const { clock, now } = moment()
    const p = parts(clock, at)
    return Math.abs(daysAway(clock, at, now)) < 14 ? `${WEEKDAY_NAMES[p.weekday]} ${p.day}` : dateText(clock, at, now)
  }
  const end = () =>
    props.how.until === null ? 'I say otherwise' : props.how.until <= moment().now ? 'it ended' : day(props.how.until)
  /** A gap stays whole: its spaces do not break. */
  const whole = (text: string) => text.split(' ').join('\u00a0')
  const sentence = () => [
    'Tell it',
    { id: 'when', text: whole(props.how.pinned ? 'in every chat' : 'when it comes up'), label: 'when' },
    'in',
    { id: 'where', text: whole(place(props.how.bank).where), label: 'where' },
    ', until',
    props.how.pinned ? 'I say otherwise' : { id: 'end', text: whole(end()), label: 'until when' },
    '.',
  ]
  const picks = (): { text: string; on: boolean; able?: boolean; pick: () => unknown }[] => {
    const { pinned, bank, until, names } = props.how
    if (active() === 'when') {
      return [
        { text: 'When it comes up', on: !pinned, pick: () => props.onWhen(false) },
        { text: 'In every chat', on: pinned, pick: () => props.onWhen(true) },
      ]
    }
    if (active() === 'where') {
      return places().map((p) => ({ text: p.pick, on: p.bank === bank, pick: () => props.onWhere(p.bank) }))
    }
    // Said just now, it already has its week.
    const fresh = until !== null && until - moment().now > WEEK - 60_000
    return [
      { text: 'I say otherwise', on: until === null, able: !names, pick: () => props.onEnd(false) },
      { text: 'A week from now', on: fresh, pick: () => props.onEnd(true) },
    ]
  }
  const say = () => {
    const { pinned, bank, until, names } = props.how
    if (active() === 'when') {
      if (pinned) {
        const { pins, main } = settings()
        const all = memories().filter((m) => m.pinned && (m.bank === bank || m.bank === main)).length
        return `Told first, whatever you ask. There is room for ${pins} like this${all > pins ? `, and there are ${all}: the ones changed last are told` : ''}.`
      }
      const words = props.words?.slice(0, 6) ?? []
      return `It comes up when a message has two of its words${settings().semantic ? ', or means the same' : ''}${words.length ? `: ${words.join(', ')}` : ''}.`
    }
    if (active() === 'where') return place(bank).who
    if (names) {
      return 'It names a ticket, a pull request or a commit, so it ends 7 days after you last said it. To keep it for good, say it without the number.'
    }
    return until === null
      ? 'It stays until you forget it.'
      : 'After that no chat is told it. It stays in Find, in case you want it back.'
  }
  return (
    <Column gap={12} testTag="telling">
      <Sentence
        testTag="told"
        parts={sentence()}
        active={active()}
        onSelect={(id: string) => props.enabled !== false && setGap((g) => (g === id ? null : (id as Gap)))}
      />
      <Show when={active()}>
        <Card gap={12} testTag="gap">
          <Row gap={8} wrap>
            <For each={picks()}>
              {(p) => (
                <Chip
                  testTag={`pick:${p.text}`}
                  selected={p.on}
                  enabled={p.able !== false && iii.env.online}
                  onPress={() => !p.on && void p.pick()}
                >
                  {p.text}
                </Chip>
              )}
            </For>
          </Row>
          <Text role="small" tone="muted">
            {say()}
          </Text>
        </Card>
      </Show>
    </Column>
  )
}

/** Runs `act` when the value changes, not at first. */
export function onChange<T>(of: () => T, act: (now: T, before: T) => void): void {
  createEffect((before: { v: T } | undefined) => {
    const v = of()
    if (before && before.v !== v) act(v, before.v)
    return { v }
  }, undefined)
}
