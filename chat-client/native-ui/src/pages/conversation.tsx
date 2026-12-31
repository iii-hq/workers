import {
  Avatar,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Icon,
  IconButton,
  iii,
  type JSX,
  type JsonObject,
  type NodeRef,
  Page,
  Row,
  Show,
  StatusPanel,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import type { Conversation, Message, Person } from '../api'
import { act, call } from '../api'
import { useBookmarks } from '../bookmarks'
import { menuOf, tellOut } from '../conversation-actions'
import { useConversationMenu } from '../conversation-menu'
import { takeLeft } from '../half-done'
import { showPerson } from '../names'
import { dot } from '../own'
import { sides } from '../parts'
import { conversation, me, online, outside, people, read, readLists, setOpen, setShown, shown } from '../state'
import { type Talk, useTalk } from '../talk'
import { textIn } from '../writing'
import { Composer } from './composer'
import { Messages } from './messages'
import { standing } from './person'

/** What stands in place of the field, with the one thing to do about it. */
const Instead = (props: { testTag: string; title: string; words?: string; children: JSX.Element }) => (
  <Card testTag={props.testTag} padding={[10, 12]}>
    <Row gap={12} align="center">
      <Column gap={2} weight={1}>
        <Text role="strong">{props.title}</Text>
        <Text role="small" tone="muted" visible={!!props.words} text={props.words ?? ''} />
      </Column>
      {props.children}
    </Row>
  </Card>
)

/** In place of the field: why nothing can be written, and what to do about it. */
export function Closed(props: { conversation: Conversation; side: number }) {
  const c = () => props.conversation
  const join = () =>
    act(async () => {
      await call('conversation::join', { conversation: c().id })
      await readLists()
    }, `join ${c().id}`)
  return (
    <Column padding={[8, props.side]}>
      <Show when={outside()}>
        <Instead testTag="read-only" title={c().blocked ?? ''}>
          <Button testTag="let-in-here" small onPress={() => void iii.nav.push('let-in')}>
            Let it in
          </Button>
        </Instead>
      </Show>
      <Show when={!outside() && !c().member && !c().archived}>
        <Instead
          testTag="not-in"
          title={`You are reading #${c().title}`}
          words="Join it to write and to be told of new messages."
        >
          <Button testTag="join" small kind="primary" onPress={() => void join()}>
            Join channel
          </Button>
        </Instead>
      </Show>
      <Show when={!outside() && (c().member || c().archived)}>
        <StatusPanel
          testTag="closed"
          variant={c().archived ? 'info' : 'warn'}
          headline={c().archived ? 'This channel is archived' : 'You cannot write here now'}
          detail={
            c().archived
              ? `It can be read, not written in.${textIn(c().id).trim() ? ' What you wrote is in Drafts & sent.' : ''}`
              : c().blocked
          }
        />
      </Show>
    </Column>
  )
}

/** The keys that send what is written, on a computer: there Enter makes a new line. */
const SEND = [{ id: 'send', keys: 'mod+enter', label: 'Send' }]

export const canWrite = (c: Conversation) => c.member && !c.archived && !c.blocked

/** Under the title: who is writing now, or what the page says when nobody is. It takes no room of its own. */
const under = (talk: Talk, words: string | null | undefined) =>
  talk.typing() ? `${talk.typing()} is writing…` : words || null

const knownAs = (name: string) => people().find((p) => p.name === name)

/** Under the name of somebody one writes to: whether they are there, and what they say of themselves. */
const howIs = (person: Person) => {
  const { status } = person
  const now = online() ? standing(person) : 'Offline'
  return [now, status && `${status.emoji} ${status.text}`.trim()].filter(Boolean).join(' · ') || 'Encrypted'
}

/** What nobody else can read says so where one looks to know where one is. */
const sealed = (c: Conversation | undefined, words: string) =>
  c && c.kind !== 'open' ? [words, 'encrypted'].filter(Boolean).join(' · ') : words

/** Over the field while the last message is not in view. */
const ToLatest = (props: { talk: Talk; side: number }) => (
  <Show when={props.talk.behind()}>
    <Row gap={8} padding={[8, props.side, 0, props.side]}>
      <Show when={props.talk.part() === 'before'}>
        <Button testTag="later" small onPress={() => void props.talk.show(props.talk.found())}>
          Later messages
        </Button>
      </Show>
      <Button testTag="to-latest" small icon="arrow-down" onPress={() => void props.talk.show(null)}>
        Jump to latest
      </Button>
    </Row>
  </Show>
)

/** The message that this conversation is opened at, taken once. */
function takeShown(id: string): string | null {
  const now = shown()
  if (now?.conversation !== id) return null
  setShown(null)
  return now.message
}

/**
 * `at`: the message it is opened at. `beside`: it stands beside the list. `onLeft`: the person is not in it any more.
 * `onAgain`: opens its page again.
 */
export function ConversationView(props: {
  id: string
  at?: string
  beside?: boolean
  onLeft?: () => void
  onAgain?: () => void
}) {
  const side = () => sides(!!props.beside)
  const c = createMemo(() => conversation(props.id))
  const talk = useTalk(props.id, null, c()?.unread ? (c()?.seen ?? 0) : 0, props.at ?? takeShown(props.id))
  createEffect(() => {
    // A link opens what it names in the first page, not in one over a list.
    const message = props.at ? null : takeShown(props.id)
    if (message) void talk.show(message)
  })
  const left = takeLeft(props.id)
  const [editing, setEditing] = createSignal<Message | null>(left?.message ?? null)
  const [stands, setStands] = createSignal('')
  let sends = () => {}
  createEffect((was: Conversation | undefined) => {
    const now = c()
    // With no list there is another team, or none.
    if (read() && was?.member && !now?.member) tellOut(was)
    if (read() && was && !now) {
      if (props.onLeft) props.onLeft()
      else setOpen(null)
    }
    return now
  }, undefined)
  const again = () => {
    if (props.onAgain) props.onAgain()
    else setOpen(props.id)
  }
  const writable = () => {
    const now = c()
    return !!now && canWrite(now)
  }
  const others = () => c()?.people.filter((p) => p.name !== me()?.name) ?? []
  /** The one other person of a direct message. */
  const other = () => (c()?.kind === 'direct' && others().length === 1 ? knownAs(others()[0].name) : undefined)
  const subtitle = () => {
    const now = c()
    if (!now) return null
    const one = other()
    if (one) return howIs(one)
    if (now.kind === 'direct') return others().length > 1 ? `${now.people.length} people, encrypted` : 'Encrypted'
    return sealed(now, now.topic || `${now.people.length} ${now.people.length === 1 ? 'person' : 'people'}`)
  }
  const isAlone = () => c()?.kind === 'direct' && others().length < 2
  /** The kit's title takes no press: what stands beside it does. */
  const details = () => {
    const one = other()
    if (one) showPerson(one.name)
    else if (c()) void iii.nav.push('details', { conversation: props.id })
  }
  let more: NodeRef | undefined
  const { on, show, sheets } = useConversationMenu({ shown: true, left: props.onLeft })
  const bookmarks = useBookmarks(c)
  return (
    <Page
      testTag="conversation"
      shortcuts={writable() ? SEND : []}
      onShortcut={() => sends()}
      title={c() ? `${c()?.kind === 'direct' ? '' : '#'}${c()?.title}` : 'Conversation'}
      subtitle={under(talk, subtitle())}
      leading={
        <Avatar
          testTag="header-face"
          visible={!!c()}
          a11yLabel={other() ? `About ${other()?.display_name}` : 'Details'}
          name={isAlone() ? (c()?.title ?? '') : ''}
          icon={isAlone() ? null : c()?.kind === 'direct' ? 'users' : c()?.kind === 'private' ? 'lock' : 'hash'}
          shape={c()?.kind === 'direct' ? 'circle' : 'rounded'}
          status={dot(other())}
          size={28}
          alignSelf="center"
          onPress={details}
        />
      }
      actions={
        <IconButton
          testTag="conversation-menu"
          ref={(node) => {
            more = node
          }}
          icon="ellipsis-vertical"
          label="More"
          visible={!!c() && menuOf(on(c() as Conversation)).length > 0}
          onPress={() => void (c() && show(c() as Conversation, more))}
        />
      }
      top={bookmarks.bar()}
      bottom={[
        <ToLatest talk={talk} side={side()} />,
        <Show when={c()} keyed={false}>
          {(now) => (
            <Show when={canWrite(now())} fallback={<Closed conversation={now()} side={side()} />}>
              <Composer
                conversation={now()}
                thread={null}
                side={side()}
                editing={editing()}
                resumed={left?.text}
                onEdited={() => setEditing(null)}
                onBack={again}
                onUnder={setStands}
                onSent={talk.wrote}
                onReady={(send) => {
                  sends = send
                }}
              />
            </Show>
          )}
        </Show>,
      ]}
    >
      <Show when={(c()?.locked ?? 0) > 0}>
        <Row gap={8} padding={[10, side(), 0, side()]}>
          <Icon name="lock" size={14} tone="muted" />
          <Text role="small" tone="muted" weight={1}>
            {c()?.locked === 1 ? 'One earlier message' : `${c()?.locked} earlier messages`} can't be opened here:
            encrypted before you or this machine could read them.
          </Text>
        </Row>
      </Show>
      <Show when={talk.place()} keyed>
        {(_) => (
          <Messages
            talk={talk}
            thread={false}
            side={side()}
            conversation={c()}
            writable={writable()}
            under={stands()}
            onEdit={setEditing}
          />
        )}
      </Show>
      {sheets()}
      {bookmarks.sheet()}
    </Page>
  )
}

/** A conversation over the list that led there, at one of its messages or at its end. */
export function PlacePage(props: { params: JsonObject }) {
  const page = usePage()
  const { params } = props
  return (
    <ConversationView
      id={String(params.conversation)}
      at={typeof params.message === 'string' ? params.message : undefined}
      onLeft={() => page.pop()}
      onAgain={() => void iii.nav.push('place', params)}
    />
  )
}

export function ThreadPage(props: { params: JsonObject }) {
  const id = String(props.params.conversation)
  const root = String(props.params.message)
  const c = createMemo(() => conversation(id))
  const at = typeof props.params.at === 'string' ? props.params.at : null
  const talk = useTalk(id, root, 0, at)
  const left = takeLeft(root)
  const [editing, setEditing] = createSignal<Message | null>(left?.message ?? null)
  const [stands, setStands] = createSignal('')
  let sends = () => {}
  const writable = () => {
    const now = c()
    return !!now && canWrite(now)
  }
  return (
    <Page
      testTag="thread"
      shortcuts={writable() ? SEND : []}
      onShortcut={() => sends()}
      title="Thread"
      subtitle={under(talk, c() ? `${c()?.kind === 'direct' ? '' : '#'}${c()?.title}` : null)}
      bottom={[
        <ToLatest talk={talk} side={sides(false)} />,
        <Show when={c()} keyed={false}>
          {(now) => (
            <Show when={canWrite(now())} fallback={<Closed conversation={now()} side={sides(false)} />}>
              <Composer
                conversation={now()}
                thread={root}
                side={sides(false)}
                editing={editing()}
                resumed={left?.text}
                onEdited={() => setEditing(null)}
                onBack={() => void iii.nav.push('thread', { conversation: id, message: root })}
                onUnder={setStands}
                onSent={talk.wrote}
                onReady={(send) => {
                  sends = send
                }}
              />
            </Show>
          )}
        </Show>,
      ]}
    >
      <Show when={talk.place()} keyed>
        {(_) => (
          <Messages
            talk={talk}
            thread
            side={sides(false)}
            conversation={c()}
            writable={writable()}
            under={stands()}
            onEdit={setEditing}
          />
        )}
      </Show>
    </Page>
  )
}
