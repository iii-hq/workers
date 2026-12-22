/** What more than one screen of an issue or a pull request draws. */

import {
  type Accessor,
  Badge,
  Button,
  CodeView,
  Column,
  createSignal,
  For,
  Icon,
  Index,
  iii,
  Match,
  Row,
  Show,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { comment, reply } from '../actions'
import { Body, type Place } from '../body'
import { type Comment, type Entry, type Item, type Ref, item as readItem, type Thread } from '../model/api'
import { numbersTo } from '../model/diff'
import { count, eventText, fileName, nameOf, whoOf } from '../model/say'
import { FN, failOf, type Reading, useSlot } from '../store'
import { isWide, Who } from '../ui'

/** The end of a piece of diff: what somebody spoke about is its last line. */
export function Hunk(props: {
  hunk: string
  path: string
  line: number | null
  side?: 'LEFT' | 'RIGHT'
  most?: number
}) {
  const lines = () => props.hunk.split('\n').filter((l) => !l.startsWith('@@'))
  const shown = () => lines().slice(-(props.most ?? 6))
  const numbers = () => numbersTo(shown(), props.line, props.side ?? 'RIGHT')
  return (
    <Column gap={6}>
      <Text role="codeSmall" tone="muted" maxLines={1} overflow="middle">
        {`${props.path}${props.line ? `, line ${props.line}` : ''}`}
      </Text>
      <CodeView
        text={shown().join('\n')}
        language="diff"
        lineNumbers={!!numbers()}
        numbers={numbers() ?? undefined}
        highlight={[shown().length]}
      />
    </Column>
  )
}

/** Somebody who speaks: who, when, and the words. */
export function Said(props: {
  comment: Pick<Comment, 'who' | 'at' | 'body'>
  at: Place
  item: Item
  badge?: { text: string; ok: boolean } | null
}) {
  return (
    <Row gap={10} align="start">
      <Who who={props.comment.who} />
      <Column weight={1} gap={4}>
        <Row gap={8} align="center" wrap>
          <Text role="strong" maxLines={1}>
            {whoOf(props.comment.who, props.item.viewer)}
          </Text>
          <Timestamp at={props.comment.at} style="relative" role="small" tone="muted" />
          <Show when={props.badge}>
            {(b: Accessor<{ text: string; ok: boolean }>) => <Badge text={b().text} variant={b().ok ? 'ok' : 'warn'} />}
          </Show>
        </Row>
        <Body text={props.comment.body} at={props.at} dense={isWide()} />
      </Column>
    </Row>
  )
}

/** What was said about a line, with the line, and an answer under it. */
export function ThreadView(props: { thread: Thread; item: Item; at: Place; bare?: boolean }) {
  const [answering, setAnswering] = createSignal(false)
  return (
    <Column gap={10} testTag={`thread-${props.thread.comment}`}>
      <Show when={!props.bare && props.thread.hunk}>
        <Hunk
          hunk={props.thread.hunk ?? ''}
          path={props.thread.path}
          line={props.thread.line}
          side={props.thread.side}
        />
      </Show>
      <Row gap={6} visible={props.thread.resolved || props.thread.outdated}>
        <Badge text="Resolved" visible={props.thread.resolved} />
        <Badge text="The line changed since" visible={props.thread.outdated} />
      </Row>
      <For each={props.thread.comments}>{(c) => <Said comment={c} at={props.at} item={props.item} />}</For>
      <Text role="small" tone="muted" visible={props.thread.more > 0}>
        {`${count(props.thread.more, 'more answer')} on GitHub`}
      </Text>
      <Show when={props.thread.comment !== null}>
        <Show
          when={answering()}
          fallback={
            <Button
              testTag={`answer-${props.thread.comment}`}
              kind="ghost"
              small
              icon="undo-2"
              alignSelf="start"
              onPress={() => setAnswering(true)}
            >
              Answer
            </Button>
          }
        >
          <Write
            testTag="thread-answer"
            placeholder={`Answer ${nameOf(props.thread.comments[0].who)}`}
            autofocus
            send={async (body) => {
              const ok = await reply(props.item.card, props.thread.comment as number, body)
              if (ok) setAnswering(false)
              return ok
            }}
          />
        </Show>
      </Show>
    </Column>
  )
}

/** A field and its Send. The words stay when it did not go. */
export function Write(props: {
  placeholder: string
  send: (body: string) => Promise<boolean>
  autofocus?: boolean
  testTag: string
  /** What its button says. */
  label?: string
  /** Beside the field while nothing is written. */
  idle?: import('@iii-dev/native-ui').JSX.Element
}) {
  const [typed, setTyped] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  const go = async () => {
    if (busy() || !typed().trim()) return
    setBusy(true)
    const ok = await props.send(typed())
    setBusy(false)
    if (ok) setTyped('')
  }
  return (
    <Row gap={10} align="end">
      <TextField
        testTag={props.testTag}
        weight={1}
        placeholder={props.placeholder}
        lines={typed().includes('\n') || typed().length > 60 ? 3 : 1}
        value={typed()}
        autofocus={props.autofocus}
        onChange={setTyped}
      />
      <Show when={typed().trim() || !props.idle} fallback={props.idle}>
        <Button
          testTag={`${props.testTag}-send`}
          kind="primary"
          loading={busy()}
          enabled={!!typed().trim()}
          onPress={() => void go()}
        >
          {props.label ?? 'Send'}
        </Button>
      </Show>
    </Row>
  )
}

const REVIEW: Record<string, { text: string; ok: boolean } | undefined> = {
  APPROVED: { text: 'approved', ok: true },
  CHANGES_REQUESTED: { text: 'asked for a change', ok: false },
  DISMISSED: { text: 'review dismissed', ok: false },
}

/** The conversation, oldest first: who spoke, and what happened in between. */
export function Talk(props: { item: Item; at: Ref }) {
  // What came before the last hundred entries, read when asked for.
  const [older, setOlder] = createSignal<{ entries: Entry[]; earlier: string | null } | null>(null)
  const [reading, setReading] = createSignal(false)
  const [failed, setFailed] = createSignal('')
  const cursor = () => (older() ? older()?.earlier : props.item.earlier)
  const before = async () => {
    const cut = cursor()
    if (!cut || reading()) return
    setReading(true)
    setFailed('')
    try {
      const { repo, number } = props.at
      const page = readItem(await iii.call(FN.item, { repo, number, before: cut }))
      if (page) setOlder({ entries: [...page.talk, ...(older()?.entries ?? [])], earlier: page.earlier })
    } catch (e) {
      setFailed(failOf(e).message)
    }
    setReading(false)
  }
  const all = () => [...(older()?.entries ?? []), ...props.item.talk]
  return (
    <Column gap={18} testTag="talk">
      <Show when={cursor()}>
        <Column gap={6}>
          <Button testTag="earlier" kind="outline" small loading={reading()} onPress={() => void before()}>
            Show what came before
          </Button>
          <Text role="small" tone="danger" visible={!!failed()}>
            {failed()}
          </Text>
        </Column>
      </Show>
      <Index each={all()}>
        {(entry) => (
          <Choose fallback={<Happened entry={entry()} item={props.item} />}>
            <Match when={entry().kind === 'comment' || entry().kind === 'review'}>
              <Spoke entry={entry()} item={props.item} at={props.at} />
            </Match>
          </Choose>
        )}
      </Index>
    </Column>
  )
}

function Spoke(props: { entry: Entry; item: Item; at: Ref }) {
  const [shown, setShown] = createSignal(false)
  const badge = () => (props.entry.kind === 'review' ? (REVIEW[props.entry.state ?? ''] ?? null) : null)
  const about = () => {
    const n = props.entry.threads.length
    return n ? `Said ${count(n, 'thing')} about the code` : ''
  }
  return (
    <Show
      when={!props.entry.hidden || shown()}
      fallback={
        <Row gap={8} align="center">
          <Text tone="muted" weight={1}>
            {`Hidden on GitHub: ${props.entry.hidden}`}
          </Text>
          <Button kind="ghost" small onPress={() => setShown(true)}>
            Show
          </Button>
        </Row>
      }
    >
      <Column gap={12}>
        <Said
          comment={{ ...props.entry, body: props.entry.body || about() }}
          at={props.at}
          item={props.item}
          badge={badge()}
        />
        <For each={props.entry.threads}>
          {(t) => (
            <Column padding={[0, 0, 0, 38]}>
              <ThreadView thread={t} item={props.item} at={props.at} />
            </Column>
          )}
        </For>
      </Column>
    </Show>
  )
}

function Happened(props: { entry: Entry; item: Item }) {
  const said = () => eventText(props.entry, props.item.viewer)
  return (
    <Show when={said()}>
      {(e: Accessor<{ icon: string; text: string }>) => (
        <Row gap={10} align="center">
          <Column width={28} align="center">
            <Icon name={e().icon} size={16} tone="muted" />
          </Column>
          <Text tone="muted" weight={1}>
            {e().text}
          </Text>
          <Timestamp at={props.entry.at} style="short" role="codeSmall" tone="faint" />
        </Row>
      )}
    </Show>
  )
}

/** The field under a conversation. */
export const Answer = (props: { item: Item; idle?: import('@iii-dev/native-ui').JSX.Element }) => (
  <Write
    testTag="comment"
    placeholder="Comment"
    send={(body) => comment(props.item.card, props.item.card.kind, body)}
    idle={props.idle}
  />
)
export const spoken = (item: Item): number =>
  item.talk.filter((e) => e.kind === 'comment' || e.kind === 'review').length
export { fileName, type Reading, useSlot }
