/** What more than one screen of an issue or a pull request draws. */

import {
  type Accessor,
  Badge,
  Card as Box,
  Button,
  CodeView,
  Column,
  createMemo,
  createSignal,
  For,
  Icon,
  iii,
  type JSX,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusPanel,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import { comment, reply } from '../actions'
import { Body, type Place } from '../body'
import {
  type Card,
  type Comment,
  type Entry,
  type Item,
  keyOf,
  type Person,
  type PullFacts,
  type Ref,
  item as readItem,
  type Thread,
  urlOf,
} from '../model/api'
import { numbersTo } from '../model/diff'
import { entryWeight, fitting, LONG, speech, threadParts, threadWeight } from '../model/much'
import { count, eventText, fileName, nameOf, pipelineSaid, sayCard, whoOf } from '../model/say'
import { cardOf, FN, failOf, type Reading, useSlot, useWords, whoOn } from '../store'
import { Act, isWide, Keyed, Section, Some, Waiting, Who } from '../ui'

/** What an answer to it is kept by: the question. The next one begins with an empty field. */
export const questionOf = (c: Card): string => `answer ${keyOf(c)} ${c.waits?.comment ?? ''} ${c.waits?.at ?? ''}`

/**
 * An item once it was read. Until then what the list says of it: its title,
 * who and when, how it stands. Never a spinner alone: older apps stretch one
 * that is all a pane has.
 */
export function ReadItem(props: { of: Reading<Item>; at: Ref; children: (i: Accessor<Item>) => JSX.Element }) {
  const known = createMemo(() => {
    // Somebody else signed in: what the lists said is not theirs to see.
    whoOn(props.at.repo)
    return props.of.value() ? null : cardOf(props.at)
  })
  return (
    <Show
      when={props.of.value()}
      fallback={
        <Show
          when={!props.of.error() && known()}
          fallback={
            <Column weight={1}>
              <Waiting of={props.of} on={urlOf(props.at)} />
            </Column>
          }
        >
          {(k: Accessor<NonNullable<ReturnType<typeof cardOf>>>) => <Early card={k().card} viewer={k().viewer} />}
        </Show>
      }
    >
      {props.children}
    </Show>
  )
}

function Early(props: { card: Card; viewer: Person }) {
  const checks = () => props.card.pr?.checks
  return (
    <Scroll weight={1} testTag="early">
      <Column gap={18} padding={16}>
        <CardHead card={props.card} />
        <StatusPanel variant="info" icon="hourglass" headline={sayCard(props.card, props.viewer) || 'Open'} />
        <Show when={checks()?.total}>
          <Section title="Pipeline" aside={pipelineSaid(checks() as PullFacts['checks'])} />
        </Show>
        <Row gap={10} align="center">
          <Spinner size={16} />
          <Text role="small" tone="muted">
            Reading the rest
          </Text>
        </Row>
        <For each={[64, 120, 88]}>{(height) => <Box height={height} />}</For>
      </Column>
    </Scroll>
  )
}

/** Its title, who and when, and how much it changes. */
export function CardHead(props: { card: Card }) {
  const pr = () => props.card.pr
  return (
    <>
      <Text testTag="title" role="title" size={24} selectable>
        {props.card.title}
      </Text>
      <Row gap={10} align="center">
        <Who who={props.card.author} size={24} />
        <Row gap={6} weight={1} align="center">
          <Text tone="muted" maxLines={1}>
            {nameOf(props.card.author)}
          </Text>
          <Timestamp at={props.card.created} style="relative" tone="muted" />
        </Row>
        <Show when={pr()}>
          <Size additions={pr()?.additions ?? 0} deletions={pr()?.deletions ?? 0} />
        </Show>
      </Row>
    </>
  )
}

export function Size(props: { additions: number; deletions: number }) {
  return (
    <Row gap={6}>
      <Text role="codeSmall" tone="success">{`+${props.additions}`}</Text>
      <Text role="codeSmall" tone="danger">{`−${props.deletions}`}</Text>
    </Row>
  )
}

/** What somebody asked: the line it is about, and their words. */
export function Asked(props: { card: Card }) {
  const waits = () => props.card.waits
  return (
    <>
      <Show when={waits()?.hunk}>
        <Hunk hunk={waits()?.hunk ?? ''} path={waits()?.path ?? ''} line={waits()?.line ?? null} side={waits()?.side} />
      </Show>
      <Show when={waits()?.text}>
        <Row gap={10}>
          <Show when={waits()?.who}>{(who: Accessor<Person>) => <Who who={who()} />}</Show>
          <Column weight={1} gap={4}>
            <Body text={waits()?.text ?? ''} at={props.card} on={props.card.url} dense />
            <Timestamp at={waits()?.at ?? null} style="relative" role="small" tone="muted" />
          </Column>
        </Row>
      </Show>
    </>
  )
}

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
  comment: Pick<Comment, 'who' | 'at' | 'body' | 'cut'> & { url?: string | null }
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
        <Body
          text={props.comment.body}
          at={props.at}
          on={props.comment.url ?? props.item.card.url}
          cut={props.comment.cut}
          dense={isWide()}
          most={LONG}
        />
      </Column>
    </Row>
  )
}

export const threadName = (t: Thread): string => `${t.path} ${t.comment ?? t.comments[0].id} ${t.line} ${t.side}`
const said = (c: Comment, i: number): string => String(c.id ?? `${c.at} ${i}`)

/** What was said about a line, with the line, and an answer under it. */
export function ThreadView(props: { thread: Thread; item: Item; at: Place; bare?: boolean }) {
  const [answering, setAnswering] = createSignal(false)
  const [whole, setWhole] = createSignal(false)
  const parts = createMemo(() => threadParts(props.thread.comments))
  const names = createMemo(() => new Map(props.thread.comments.map((c, i) => [c, said(c, i)])))
  const by = (c: Comment) => names().get(c) ?? ''
  const one = (c: Accessor<Comment>) => <Said comment={c()} at={props.at} item={props.item} />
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
      <Keyed each={parts()[0]} by={by}>
        {one}
      </Keyed>
      <Show when={parts()[1].length}>
        <Show
          when={whole()}
          fallback={
            <Button testTag="whole-thread" kind="ghost" small alignSelf="start" onPress={() => setWhole(true)}>
              {`Show ${count(parts()[1].length, 'answer')} in between`}
            </Button>
          }
        >
          <Some each={parts()[1]} by={by} weigh={speech}>
            {one}
          </Some>
        </Show>
      </Show>
      <Keyed each={parts()[2]} by={by}>
        {one}
      </Keyed>
      <Button
        testTag="more-answers"
        kind="ghost"
        small
        icon="external-link"
        alignSelf="start"
        visible={props.thread.more > 0}
        onPress={() => void iii.openUrl(`${props.item.card.url}#discussion_r${props.thread.comment}`)}
      >
        {`Show ${count(props.thread.more, 'more answer')} on GitHub`}
      </Button>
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
            repo={props.item.card.repo}
            about={`thread ${keyOf(props.item.card)} ${props.thread.comment}`}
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
  /** Where it goes, and what it is written about, by its name: the words are kept by both. */
  repo: string
  about: string
  /** What its button says. */
  label?: string
  /** Beside the field while nothing is written. */
  idle?: import('@iii-dev/native-ui').JSX.Element
}) {
  const [typed, setTyped, send, going] = useWords(props.repo, props.about)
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
        <Act
          testTag={`${props.testTag}-send`}
          kind="primary"
          loading={going()}
          enabled={!!typed().trim()}
          onPress={() => void send(props.send)}
        >
          {props.label ?? 'Send'}
        </Act>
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
  const [asked, setAsked] = createSignal(0)
  const cursor = () => (older() ? older()?.earlier : props.item.earlier)
  const before = async () => {
    const cut = cursor()
    if (!cut || reading()) return
    setReading(true)
    setFailed('')
    try {
      const { repo, number } = props.at
      const page = readItem(await iii.call(FN.item, { repo, number, before: cut }))
      if (page) {
        setOlder({ entries: [...page.talk, ...(older()?.entries ?? [])], earlier: page.earlier })
        setAsked(asked() + 1)
      }
    } catch (e) {
      setFailed(failOf(e).message)
    }
    setReading(false)
  }
  const nameIn = (e: Entry) => `${e.kind} ${e.id ?? `${e.at} ${e.who.login}`}`
  // More is said and the part that is read again begins later: what was between the two parts stays.
  const recent = createMemo<Entry[]>((was) => {
    const now = props.item.talk
    const began = older() && now.length ? was.findIndex((e) => nameIn(e) === nameIn(now[0])) : 0
    if (began < 0) setOlder(null)
    return began > 0 ? [...was.slice(0, began), ...now] : now
  }, [])
  const all = createMemo(() => [...(older()?.entries ?? []), ...recent()])
  const names = createMemo(() => {
    const seen = new Map<string, number>()
    return new Map(
      all().map((e) => {
        const name = nameIn(e)
        seen.set(name, (seen.get(name) ?? 0) + 1)
        return [e, `${name} ${seen.get(name)}`]
      }),
    )
  })
  // The newest that fit, and what is on screen stays when more is said.
  const first = createMemo<{ name: string; asked: number }>(
    (was) => {
      const list = all()
      const before = list.findIndex((e) => names().get(e) === was.name)
      if (before >= 0 && was.asked === asked()) return was
      const rest = before < 0 ? list : list.slice(0, before)
      const n = fitting([...rest].reverse(), entryWeight)
      return { name: names().get(rest[rest.length - n]) ?? '', asked: asked() }
    },
    { name: '', asked: 0 },
  )
  const from = createMemo(() =>
    Math.max(
      0,
      all().findIndex((e) => names().get(e) === first().name),
    ),
  )
  return (
    <Column gap={18} testTag="talk">
      <Show when={from() || cursor()}>
        <Column gap={6}>
          <Button
            testTag="earlier"
            kind="outline"
            small
            loading={reading()}
            onPress={() => (from() ? setAsked(asked() + 1) : void before())}
          >
            Show what came before
          </Button>
          <Text role="small" tone="danger" visible={!!failed()}>
            {failed()}
          </Text>
        </Column>
      </Show>
      <Keyed each={all().slice(from())} by={(e) => names().get(e) ?? ''}>
        {(entry) => (
          <Show
            when={entry().kind === 'comment' || entry().kind === 'review'}
            fallback={<Happened entry={entry()} item={props.item} />}
          >
            <Spoke entry={entry()} item={props.item} at={props.at} />
          </Show>
        )}
      </Keyed>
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
        <Some each={props.entry.threads} by={threadName} weigh={threadWeight}>
          {(t) => (
            <Column padding={[0, 0, 0, 38]}>
              <ThreadView thread={t()} item={props.item} at={props.at} />
            </Column>
          )}
        </Some>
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
    repo={props.item.card.repo}
    about={`comment ${keyOf(props.item.card)}`}
    placeholder="Comment"
    send={(body) => comment(props.item.card, props.item.card.kind, body)}
    idle={props.idle}
  />
)
/** How many comments it has; null when only the last part was read. */
export const spoken = (item: Item): number | null =>
  item.earlier ? null : item.talk.filter((e) => e.kind === 'comment' || e.kind === 'review').length
export const comments = (item: Item): string => {
  const n = spoken(item)
  return n === null ? 'Comments' : count(n, 'comment')
}
export { fileName, type Reading, useSlot }
