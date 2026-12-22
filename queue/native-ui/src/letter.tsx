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
  iii,
  type JsonValue,
  Row,
  Segmented,
  Sentence,
  Show,
  Steps,
  Text,
  ValueView,
  withValueAt,
} from '@iii-dev/native-ui'
import type { Letter } from './model/api'
import { arranged, expiryOf, hintsFor, isExpired, type Reading, titleText, withData } from './model/letters'
import { count, onText, spanText, whenText } from './model/time'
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
  set: (data: JsonValue) => void
  changes: Accessor<number>
  /** The group it is read with, as it is. */
  reading: Accessor<Reading>
  /** The group with the changed data in it. */
  changed: Accessor<Reading>
  title: Accessor<string>
}

export function createDraft(queue: string, letter: Accessor<Letter>): Draft {
  const [edited, setEdited] = createSignal<{ id: string; data: JsonValue } | null>(null)
  const group = createMemo(() => {
    const letters = lettersOf(queue)
    // It may have left the list already: it is still read with the others.
    return letters.some((l) => l.id === letter().id) ? letters : [...letters, letter()]
  })
  const reading = createMemo(() => (group() === lettersOf(queue) ? readingOf(queue) : readFor(queue, group())))
  const was = createMemo(() => arranged(letter().data, reading()))
  const data = (): JsonValue => {
    const e = edited()
    return e && e.id === letter().id ? e.data : was()
  }
  const changes = createMemo(() => changesIn(letter().data, data()))
  const changed = createMemo(() => (changes() ? readFor(queue, withData(group(), letter().id, data())) : reading()))
  return {
    queue,
    letter,
    was,
    data,
    set: (next) => setEdited({ id: letter().id, data: next }),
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

/** The data, field by field or as it is, and with `editable` a field each to change. */
export function Inside(props: { draft: Draft; editable?: boolean; title: string }) {
  const d = () => props.draft
  const [raw, setRaw] = createSignal(0)
  return (
    <Column gap={8} testTag="inside">
      <Row gap={12} align="center">
        <Text role="micro" tone="muted" weight={1} maxLines={1}>
          {props.title}
        </Text>
        <Segmented testTag="inside-as" compact options={['Fields', 'JSON']} selected={raw()} onSelect={setRaw} />
      </Row>
      <Show
        when={raw() === 0}
        fallback={
          <CodeView testTag="inside-json" text={JSON.stringify(d().data(), null, 2)} language="json" selectable />
        }
      >
        <ValueView
          testTag="inside-fields"
          value={d().data()}
          base={d().was()}
          editable={props.editable}
          hints={hintsFor(d().data(), d().reading(), d().changed().odd.get(d().letter().id))}
          onEdit={(path, value) => d().set(withValueAt(d().data(), path, value))}
        />
      </Show>
    </Column>
  )
}

export function Changes(props: { draft: Draft; done?: boolean }) {
  return (
    <Section title={props.done ? 'WHAT CHANGED' : 'WHAT CHANGES'} testTag="changes">
      <Diff testTag="diff" kind="block" before={props.draft.was()} after={props.draft.data()} />
    </Section>
  )
}
