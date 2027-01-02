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
  type NodeRef,
  onCleanup,
  Row,
  Scroll,
  Sentence,
  Show,
  Spinner,
  StatusPanel,
  Text,
  TextField,
  untrack,
} from '@iii-dev/native-ui'
import { forget, reword, right } from './actions'
import { acted, leftAs, MOMENT, type Shown, useHand, useShown } from './hand'
import { keyOf, type Memory } from './model/api'
import { count, dateText, daysAway, parts, WEEKDAY_NAMES } from './model/time'
import { capital, clipped, dayTime, quote, TOO_LONG, tooLong, tooShort, WEEK } from './model/words'
import { everyStep } from './slices'
import {
  elsewhere,
  load,
  loadError,
  mark,
  memories,
  memory,
  moment,
  place,
  places,
  ready,
  settings,
  sourceOf,
  useMemory,
  useWhere,
} from './store'
import { isIt, isSame, type Who, whoOf } from './who'
import { askedOf, begin, drop, go, isWriting, landed, send, take, useWriting, write, writingId } from './writing'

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
  useWhere()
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

/** Rows drawn in one go: a screen of a phone. */
const RISE = 10
/** Of `most` rows, how many are drawn now: the first ones at once and the others a step later each few. Other ones, `of` something else, begin again. */
export function useRising(most: () => number, of: () => unknown = () => null): () => number {
  let [n, was] = [RISE, untrack(of)]
  const [steps, setSteps] = createSignal(0)
  const now = createMemo(() => {
    steps()
    if (of() !== was) [n, was] = [RISE, of()]
    return Math.min(n, most())
  })
  createEffect(() => {
    if (now() >= most()) return
    const rise = (): boolean => {
      n = now() + RISE
      setSteps((s) => s + 1)
      return false
    }
    onCleanup(everyStep(rise, true))
  })
  return now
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

/** Which memory of a page is open under the finger. */
export interface Opened {
  /** Who it is; '': none is. */
  at: () => Who
  /** The person said it is right, or forgot it: this one is done. */
  settled: (m: Memory, right: boolean) => void
  is: (m: Memory | null) => boolean
  toggle: (m: Memory) => void
  show: (m: Memory) => void
  close: () => void
}

export function useOpened(settled?: (m: Memory, right: boolean) => void): Opened {
  const [at, set] = createSignal<Who>('')
  const is = (m: Memory | null) => isIt(at(), m)
  return {
    at,
    settled: (m, right) => {
      if (settled) settled(m, right)
      // Answered late, with another one open by now: that one stays.
      else if (is(m)) set('')
    },
    is,
    toggle: (m) => set(is(m) ? '' : whoOf(m)),
    show: (m) => set(whoOf(m)),
    close: () => set(''),
  }
}

/** The rows, each the same wherever its memory goes, and the open one where it was when it left them: it goes when the person has read why. */
export const useHeld = (rows: () => readonly Memory[], opened: Opened): Accessor<readonly Who[]> =>
  createMemo<readonly Who[]>((was) => {
    const [now, at] = [rows().map(whoOf), opened.at()]
    const i = at ? was.findIndex((who) => isSame(who, at)) : -1
    return i < 0 || now.some((who) => isSame(who, at)) ? now : [...now.slice(0, i), was[i], ...now.slice(i)]
  }, [])

/** What a memory an agent wrote says of where it came from. */
export const written = (m: Memory): string =>
  m.note
    ? 'Nobody said it. An agent wrote it down while it worked.'
    : 'An agent wrote it down first. You made it yours.'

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
    if (m.agent) return written(m)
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

/** When the conversation it came from taught it: said more than once, or by an agent before, that was the first time. */
export const learntAt = (m: Memory): number => (m.said > 1 || m.agent ? m.first : m.last)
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
      <Busy testTag={`right:${key()}`} kind="primary" about={mark(props.memory)} act={() => decide(right, true)}>
        That’s right
      </Busy>
      <Busy testTag={`change:${key()}`} kind="outline" about={mark(props.memory)} act={() => begin(props.memory)}>
        Change
      </Busy>
      <Busy testTag={`forget:${key()}`} kind="outline" about={mark(props.memory)} act={() => decide(forget, false)}>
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

/** What is being done, by the memory it is done to: no other button of it is an answer too. */
const doing = new Set<string>()

/** Does one thing to `about`, unless something is being done to it. */
export async function once(about: string | undefined, act: () => unknown, byKey = false): Promise<void> {
  if (about && doing.has(about)) return
  if (about) doing.add(about)
  try {
    await act()
  } finally {
    if (about) doing.delete(about)
    // A key is not under a finger that may land on what came in its place.
    if (!byKey) acted()
  }
}

/** A button that takes a tap once, and only for what was there when the finger came down. */
export function Busy(props: {
  testTag: string
  kind: 'primary' | 'outline' | 'ghost' | 'destructive'
  /** What it does: a promise is waited for. */
  act: () => unknown
  /** What it does it to, the `mark` of a memory: another one is not what the finger came down on. */
  about?: string
  /** It needs no worker. */
  offline?: boolean
  large?: boolean
  visible?: boolean
  enabled?: boolean
  weight?: number
  children?: JSX.Element
}) {
  const [busy, setBusy] = createSignal(false)
  const steady = useHand(() => props.about)
  const press = () => {
    if (busy() || !steady()) return
    void once(props.about, () => {
      const done = props.act()
      if (!(done instanceof Promise)) return
      setBusy(true)
      // What it did is on screen, and stays there a moment before it can be done again.
      return done.finally(() => setTimeout(() => setBusy(false), MOMENT))
    })
  }
  return (
    <Button
      testTag={props.testTag}
      kind={props.kind}
      small={!props.large}
      visible={props.visible}
      weight={props.weight}
      enabled={(props.offline || iii.env.online) && props.enabled !== false}
      loading={busy()}
      onPress={press}
    >
      {props.children}
    </Button>
  )
}

/** What a memory is asked, or, while somebody else’s words or none are there, what they did: it is read first. */
export function Answers(props: {
  news: string | null
  /** What was read: the marks of the memories, as they are now. */
  about: string
  got: () => void
  large?: boolean
  children: JSX.Element
}) {
  return (
    <Show when={props.news} fallback={props.children}>
      {(news) => (
        <Row gap={12} align="center" weight={props.large ? 1 : undefined}>
          <Text testTag="news" role={props.large ? 'body' : 'small'} tone="warning" weight={1} text={news()} />
          <Busy testTag="got" kind="outline" offline large={props.large} about={props.about} act={props.got}>
            Got it
          </Busy>
        </Row>
      )}
    </Show>
  )
}

/** New words for a memory, written over the ones it had when they were begun. */
export interface Draft {
  text: () => string
  setText: (text: string) => void
  /** Begins again, from the words it has now. */
  theirs: () => void
  /** Nothing to save: the same words, or hardly any. */
  clean: () => boolean
  /** Why these can't be a memory. */
  error: () => string | null
  /** The memory, when it says something else than it did then, or is gone. */
  meanwhile: () => Memory | null
  /** What says it now, for the person's words to go over: itself, or the one that took its place; null: none does. */
  instead: () => Memory | null
  /** The new words go over the ones of now. */
  mine: () => void
  able: () => boolean
  save: () => Promise<void>
  leave: () => void
  /** The person asked for it, and didn't only come back to it: the keyboard is for it. Another each time they do. */
  asked: () => object | null
}

/** `read`: the person says which words stay, so they read what somebody else did. */
export function useDraft(of: Accessor<Memory | null>, read: () => void): Draft {
  const writing = useWriting(of)
  const id = () => writing()?.id ?? ''
  const from = () => writing()?.from ?? null
  const text = () => writing()?.text ?? ''
  const over = (put: (id: string, m: Memory) => void) => () => {
    const m = instead()
    if (!m) return
    put(id(), m)
    read()
  }
  const clean = () => {
    const words = text().trim()
    const now = of()
    return words === (from()?.text ?? '') || words === now?.text || tooShort(words)
  }
  const error = () => (tooLong(text()) ? TOO_LONG : null)
  const meanwhile = () => {
    const [then, now] = [from(), of()]
    // The person's own: told before the answer comes, or by somebody else too.
    if (now?.gone === null && (now.text === writing()?.sent || now.text === text().trim())) return null
    return then && now && (now.text !== then.text || now.gone !== then.gone) ? now : null
  }
  const instead = () => {
    const now = meanwhile()
    if (!now || now.gone === null) return now
    const by = now.into ? memory(keyOf(now.bank, now.into)) : null
    return isWriting(by) ? null : by
  }
  const able = () => !clean() && !error() && !meanwhile() && writing()?.sent === null
  const save = async () => {
    const [m, at, words] = [of(), id(), text().trim()]
    if (!m || !able()) return
    send(at, words)
    await reword(m, words, (after) => landed(at, words, after)).finally(() => send(at, null))
  }
  return {
    text,
    setText: (text) => write(id(), text),
    theirs: over(take),
    clean,
    error,
    meanwhile,
    instead,
    mine: over(go),
    able,
    save,
    leave: () => drop(id()),
    asked: () => askedOf(writing()),
  }
}

/** Somebody else changed the memory while the person wrote: whose words stay is theirs to say. */
export function Meanwhile(props: { draft: Draft }) {
  return (
    <Show when={props.draft.meanwhile()}>
      {(now) => (
        <Card tone="warning" gap={10} testTag="meanwhile">
          <Text role="micro" tone="warning">
            {`IT ${now().gone === null ? 'CHANGED' : now().into ? 'WAS REPLACED' : elsewhere(now()) ? 'LEFT HERE' : 'WAS FORGOTTEN'} WHILE YOU WROTE`}
          </Text>
          <Show when={props.draft.instead()} fallback={<Text>Your words stay here, to read and copy.</Text>}>
            {(it) => (
              <>
                <Text>{it().text}</Text>
                <Row gap={8}>
                  <Busy testTag="mine" kind="outline" offline about={mark(it())} act={props.draft.mine}>
                    Keep mine
                  </Busy>
                  <Busy testTag="theirs" kind="outline" offline about={mark(it())} act={props.draft.theirs}>
                    Take these
                  </Busy>
                </Row>
              </>
            )}
          </Show>
        </Card>
      )}
    </Show>
  )
}

/** Changing the words in place, while they are being changed; else what is inside. */
export function Rewording(props: { memory: Memory; read: () => void; children?: JSX.Element }) {
  // One for each: what the field still tells as another memory comes is of the one it was for.
  return (
    <Show keyed when={writingId(props.memory)} fallback={props.children}>
      <Editor memory={props.memory} read={props.read} />
    </Show>
  )
}

/** The field, what changes, and Save. */
function Editor(props: { memory: Memory; read: () => void }) {
  const draft = useDraft(
    () => props.memory,
    () => props.read(),
  )
  let field: NodeRef | undefined
  // Asked for again with the field there already: the keyboard goes to it.
  createEffect((had: object | null | undefined) => {
    const asked = draft.asked()
    if (had !== undefined && asked && asked !== had && field) iii.ui.focus(field)
    return asked
  }, undefined)
  return (
    <Column gap={10}>
      <TextField
        testTag="draft"
        lines={2}
        ref={(node: NodeRef) => {
          field = node
        }}
        autofocus={untrack(draft.asked) !== null}
        value={draft.text()}
        onChange={draft.setText}
        placeholder="The new words"
        error={draft.error()}
      />
      <Meanwhile draft={draft} />
      <Diff
        testTag="draft-diff"
        kind="words"
        visible={!draft.clean()}
        before={props.memory.text}
        after={draft.text().trim()}
      />
      <Row gap={8}>
        <Busy testTag="save" kind="primary" enabled={draft.able()} act={draft.save}>
          Save
        </Busy>
        <Busy testTag="leave" kind="outline" offline act={draft.leave}>
          Leave it
        </Busy>
      </Row>
    </Column>
  )
}

/** What opens under a memory: where it came from, and what to do with it. */
export function Open(props: {
  memory: Memory
  opened: Opened
  shown?: Shown
  all?: () => void
  children?: JSX.Element
}) {
  const shown = props.shown ?? useShown(() => [props.memory])
  const got = () => {
    const { memory: m, opened } = props
    if (m.gone === null) shown.got()
    else opened.settled(m, false)
  }
  return (
    <Column gap={12} padding={[4, 0, 0, 0]} testTag={`open:${props.memory.key}`}>
      <Heard memory={props.memory} />
      <Rewording memory={props.memory} read={shown.got}>
        <Answers news={shown.news() ?? leftAs(props.memory)} about={mark(props.memory)} got={got}>
          <Decide memory={props.memory} opened={props.opened} all={props.all}>
            {props.children}
          </Decide>
        </Answers>
      </Rewording>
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

interface Pick {
  text: string
  on: boolean
  able?: boolean
  pick: () => unknown
}

/** One way to fill a gap. */
function Choose(props: { of: Pick | undefined; among: string; able: boolean; about?: string }) {
  const steady = useHand(() => `${props.about} ${props.among}`)
  const able = () => props.able && props.of?.able !== false && iii.env.online
  const press = () => {
    const { of, about } = props
    if (of && !of.on && able() && steady()) void once(about, of.pick)
  }
  return (
    <Chip testTag={`pick:${props.of?.text ?? ''}`} selected={props.of?.on === true} enabled={able()} onPress={press}>
      {props.of?.text ?? ''}
    </Chip>
  )
}

export function Telling(props: {
  /** The memory it is about, by its `mark`: a tap is not for another one. */
  about?: string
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
  const picks = (): Pick[] => {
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
            <For each={picks().map((p) => p.text)}>
              {(text) => (
                <Choose
                  of={picks().find((p) => p.text === text)}
                  among={`${picks().map((p) => p.text)}`}
                  able={props.enabled !== false}
                  about={props.about}
                />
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
