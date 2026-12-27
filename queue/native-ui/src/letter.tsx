/** What one message shows, on its own page and beside the table: why it gave up, what is inside, what to change. */

import {
  type Accessor,
  Button,
  Card,
  CodeView,
  Column,
  createMemo,
  createSignal,
  Diff,
  For,
  iii,
  type JsonValue,
  Row,
  Segmented,
  Sentence,
  Show,
  Steps,
  Text,
  ValueView,
  valueAt,
  withValueAt,
} from '@iii-dev/native-ui'
import type { Change } from './actions'
import type { Letter } from './model/api'
import {
  arranged,
  expiryOf,
  firstOf,
  hintsFor,
  isExpired,
  type Part,
  partsOf,
  type Reading,
  startText,
  titleText,
  tooLong,
  withData,
} from './model/letters'
import { count, listText, onText, plural, spanText, whenText } from './model/time'
import { changesIn, errorsOf, stepsOf } from './model/tries'
import { clock, lettersOf, now, readFor, readingOf } from './store'
import { inked, Section } from './ui'

/** A message being read, and what was changed in it. */
export interface Draft {
  queue: string
  letter: Accessor<Letter>
  /** As it came, its fields in reading order. */
  was: Accessor<JsonValue>
  data: Accessor<JsonValue>
  /** Puts a value where `path` says. */
  edit: (path: Change['path'], value: JsonValue) => void
  /** As it came again. */
  reset: () => void
  /** What differs from how it came, place by place. */
  changes: Accessor<readonly Change[]>
  /** The group it is read with, as it is. */
  reading: Accessor<Reading>
  /** The group with the changed data in it. */
  changed: Accessor<Reading>
  title: Accessor<string>
}

const NONE: readonly Change[] = []

export function createDraft(queue: string, letter: Accessor<Letter>): Draft {
  const [edited, setEdited] = createSignal<{ id: string; changes: readonly Change[] } | null>(null)
  const group = createMemo(() => {
    const letters = lettersOf(queue)
    // It may have left the list already: it is still read with the others.
    return letters.some((l) => l.id === letter().id) ? letters : [...letters, letter()]
  })
  const reading = createMemo(() => (group() === lettersOf(queue) ? readingOf(queue) : readFor(queue, group())))
  const inside = createMemo(() => letter().data)
  /** The fields that come first: while they are the same, so is the message, whatever became of the others. */
  const order = createMemo(() => firstOf(reading()), [], {
    equals: (a, b) => a.length === b.length && a.every((name, i) => name === b[i]),
  })
  const was = createMemo(() => arranged(inside(), order()))
  const changes = createMemo((): readonly Change[] => {
    const e = edited()
    return e && e.id === letter().id ? e.changes : NONE
  })
  const data = createMemo(() => changes().reduce((d, c) => withValueAt(d, c.path, c.value), was()))
  const changed = createMemo(() =>
    changes().length ? readFor(queue, withData(group(), letter().id, data())) : reading(),
  )
  const edit = (path: Change['path'], value: JsonValue) => {
    // What was put here or further in before counts no more, and a value as it came is no change.
    const others = changes().filter((c) => !path.every((step, i) => c.path[i] === step))
    const before = others.reduce((d, c) => withValueAt(d, c.path, c.value), was())
    const same = changesIn(valueAt(before, path) ?? null, value) === 0 && valueAt(before, path) !== undefined
    setEdited({ id: letter().id, changes: same ? others : [...others, { path: [...path], value }] })
  }
  return {
    queue,
    letter,
    was,
    data,
    edit,
    reset: () => setEdited(null),
    changes,
    reading,
    changed,
    title: () => titleText({ ...letter(), data: data() }, reading()),
  }
}

/** `emails · sent today at 13:16:47`. */
export const letterLine = (queue: string, letter: Letter): string =>
  letter.sentAt === null ? queue : `${queue} · sent ${onText(clock(), letter.sentAt, now(), true)}`

/** How often it was tried, how far apart, and what each said when it was kept. */
export function Why(props: { letter: Letter; small?: boolean }) {
  const steps = () => stepsOf(props.letter)
  const kept = () => props.letter.tries
  const [picked, setPicked] = createSignal<number | null>(null)
  const at = () => Math.min(picked() ?? kept().length - 1, kept().length - 1)
  const said = () => kept()[at()]?.error ?? props.letter.error
  const line = () => {
    const t = kept()[at()]
    if (!t) return null
    const same = kept().length > 1 && errorsOf(props.letter) === 1
    if (same && picked() === null) return `Each try said the same. The last one took ${spanText(t.tookMs)}.`
    const which = props.letter.attempts - kept().length + at() + 1
    return `Try ${which} of ${props.letter.attempts}, ${whenText(clock(), t.at, now(), true)}, took ${spanText(t.tookMs)}`
  }
  const copyTrace = async () => {
    await iii.clipboard.writeText(props.letter.traceId ?? '')
    iii.ui.toast('Trace id copied')
  }
  return (
    <Column gap={12} testTag="why">
      <Row gap={12} align="center">
        <Text role={props.small ? 'title' : 'display'} weight={1}>
          {props.letter.attempts > 0 ? `Gave up after ${count(props.letter.attempts, 'try', 'tries')}` : 'Gave up'}
        </Text>
        <Text role="small" tone="muted" visible={!kept().length && !!steps() && (steps()?.length ?? 0) > 1}>
          at least this far apart
        </Text>
      </Row>
      <Show when={(steps()?.length ?? 0) > 1}>
        <Steps
          testTag="tries"
          axis="horizontal"
          items={steps() ?? []}
          onSelect={kept().length ? (i) => setPicked(i) : undefined}
        />
      </Show>
      <Show
        when={said()}
        fallback={
          <Row gap={12} align="center" testTag="no-error">
            <Text role="small" tone="muted" weight={1}>
              {props.letter.traceId
                ? 'The queue didn’t keep the error. Its trace may have it.'
                : 'The queue didn’t keep the error.'}
            </Text>
            <Button
              small
              kind="outline"
              testTag="copy-trace"
              visible={!!props.letter.traceId}
              onPress={() => void copyTrace()}
            >
              Copy trace id
            </Button>
          </Row>
        }
      >
        {(error: Accessor<string>) => (
          <Card gap={8} tone="danger" testTag="error-said">
            <Text role="code" selectable maxLines={12} testTag="error-text">
              {error()}
            </Text>
            <Row gap={12} align="center" visible={!!line() || !!props.letter.traceId}>
              <Text role="small" tone="muted" weight={1} testTag="error-line">
                {line() ?? ''}
              </Text>
              <Button
                small
                kind="ghost"
                testTag="copy-trace"
                visible={!!props.letter.traceId}
                onPress={() => void copyTrace()}
              >
                Copy trace id
              </Button>
            </Row>
          </Card>
        )}
      </Show>
    </Column>
  )
}

/** What sets it apart from the others: odd in a field, or past its own deadline. Says when a change settles it. */
export function Apart(props: { draft: Draft }) {
  const d = () => props.draft
  const odd = () => d().reading().odd.get(d().letter().id)
  const still = () => d().changed().odd.get(d().letter().id)
  const others = () => d().reading().count - 1
  const expired = () => {
    const letter = { ...d().letter(), data: d().data() }
    return isExpired(letter, d().reading(), now()) ? expiryOf(letter, d().reading()) : null
  }
  return (
    <>
      <Show when={odd()}>
        {(was) => (
          <Show
            when={still()}
            fallback={
              <Card gap={4} testTag="like-the-others">
                <Text role="strong">{`Now it looks like the other ${others()}`}</Text>
                <Text tone="secondary">{`${was().field} ${was().right} in all of them.`}</Text>
              </Card>
            }
          >
            {(is) => (
              <Card gap={4} tone="attention" testTag="odd">
                <Text role="strong">{`Not like the other ${others()}`}</Text>
                <Sentence role="body" parts={inked(`*${is().field}* ${is().says}. ${is().others}`)} />
              </Card>
            )}
          </Show>
        )}
      </Show>
      <Show when={expired()}>
        {(at) => (
          <Card gap={4} tone="attention" testTag="expired">
            <Text role="strong">It has expired</Text>
            <Text tone="secondary">
              {`Its ${d().reading().expires} was ${whenText(clock(), at(), now())}: what it says may not work any more.`}
            </Text>
          </Card>
        )}
      </Show>
    </>
  )
}

/** The fields typed over with a number this app can't send to the last digit. */
export const typedTooLong = (draft: Draft): string[] => [
  ...new Set(draft.changes().flatMap((c) => (tooLong(c.value).length ? [String(c.path[0] ?? '')] : []))),
]

const theNumbers = (names: readonly string[]) =>
  `${names[0] ? listText(names) : 'This'} ${plural(names.length, 'is a number', 'are numbers')} with more digits than this app can`
export const unsendable = (names: readonly string[]): string =>
  `${theNumbers(names)} send. Nothing goes until it is shorter.`
const unshown = (names: readonly string[], editable: boolean): string | null =>
  names.length
    ? `${theNumbers(names)} show: the last ones here may be wrong.${editable ? ' Left alone, it goes back as it is stored.' : ''}`
    : null

/** The data, field by field or as it is, and with `editable` a field each to change. */
export function Inside(props: {
  draft: Draft
  editable?: boolean
  title: string
  /** False while what is typed may be meant for the message that was here before. */
  ready?: () => boolean
}) {
  const d = () => props.draft
  const [raw, setRaw] = createSignal(0)
  const digits = () => {
    const typed = typedTooLong(d())
    return typed.length ? unsendable(typed) : unshown(tooLong(d().data()), !!props.editable)
  }
  const now = createMemo(() => partsOf({ data: d().data(), cut: d().letter().cut }))
  const before = createMemo(() => (d().changes().length ? partsOf({ data: d().was(), cut: d().letter().cut }) : now()))
  const asText = () => raw() === 1 && now().whole !== undefined
  return (
    <Column gap={8} testTag="inside">
      <Row gap={12} align="center">
        <Text role="micro" tone="muted" weight={1} maxLines={1}>
          {props.title}
        </Text>
        <Show when={now().whole !== undefined}>
          <Segmented testTag="inside-as" compact options={['Fields', 'JSON']} selected={raw()} onSelect={setRaw} />
        </Show>
      </Row>
      <Show when={now().whole !== undefined && !asText()}>
        <ValueView
          testTag="inside-fields"
          value={now().whole ?? null}
          base={before().whole ?? null}
          editable={props.editable}
          hints={hintsFor(now().whole ?? null, d().reading(), d().changed().odd.get(d().letter().id))}
          onEdit={(path, value) => props.ready?.() !== false && d().edit(path, value)}
        />
      </Show>
      <Show when={asText()}>
        <CodeView
          testTag="inside-json"
          text={JSON.stringify(now().whole ?? null, null, 2)}
          language="json"
          selectable
        />
      </Show>
      <For each={now().parts}>{(part) => <Start part={part} />}</For>
      <Text role="small" tone="muted" visible={!!digits()} testTag="digits">
        {digits() ?? ''}
      </Text>
    </Column>
  )
}

/** Something too long to show whole: how much there is of it, and its start. */
function Start(props: { part: Part }) {
  const tag = () => (props.part.field === null ? 'cut' : `cut-${props.part.field}`)
  return (
    <Column gap={4} testTag={tag()}>
      <Row gap={12} align="center">
        <Text role="codeSmall" maxLines={1} visible={props.part.field !== null}>
          {props.part.field ?? ''}
        </Text>
        <Text role="small" tone="muted" weight={1} align={props.part.field === null ? 'start' : 'end'}>
          {props.part.said}
        </Text>
      </Row>
      <Show when={props.part.value !== null}>
        <CodeView
          testTag={`${tag()}-text`}
          text={startText(props.part.value)}
          language={typeof props.part.value === 'string' ? undefined : 'json'}
          wrap={typeof props.part.value === 'string'}
          selectable
        />
      </Show>
    </Column>
  )
}

/** Whether any of it shows as fields: what is only its start can't be changed here. */
export const hasFields = (letter: Letter): boolean => partsOf(letter).whole !== undefined

export function Changes(props: { draft: Draft; done?: boolean }) {
  const whole = (data: JsonValue) => partsOf({ data, cut: props.draft.letter().cut }).whole ?? null
  return (
    <Section title={props.done ? 'WHAT CHANGED' : 'WHAT CHANGES'} testTag="changes">
      <Diff testTag="diff" kind="block" before={whole(props.draft.was())} after={whole(props.draft.data())} />
    </Section>
  )
}
