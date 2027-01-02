import {
  Avatar,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  Icon,
  IconButton,
  iii,
  type JSX,
  type JsonObject,
  type NodeRef,
  onCleanup,
  Page,
  Row,
  Show,
  Spacer,
  StatusPanel,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import type { Conversation, Message, Person } from '../api'
import { act, call } from '../api'
import { useBookmarks } from '../bookmarks'
import { tellOut } from '../conversation-actions'
import { useConversationMenu } from '../conversation-menu'
import { type Field, useField } from '../half-done'
import { showPerson } from '../names'
import { dot } from '../own'
import {
  Between,
  columnWidth,
  dots,
  edge,
  fieldSide,
  firstName,
  Head,
  hasHeads,
  hasRoom,
  isComputer,
  isOpened,
  joined,
  lookOf,
  NO_LOOK,
  sides,
  threadWidth,
} from '../parts'
import {
  conversation,
  me,
  online,
  outside,
  people,
  read,
  readLists,
  setAside,
  setOpen,
  setShown,
  shown,
} from '../state'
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
              ? `It can be read, not written in.${textIn(c().id).trim() ? ' What you wrote is in Drafts and sent.' : ''}`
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
  return dots(now, status && `${status.emoji} ${status.text}`.trim()) || 'Encrypted'
}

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

/** Under the messages: the way to the last one, and the field or why there is none. */
const Foot = (props: {
  talk: Talk
  conversation: Conversation | undefined
  thread: string | null
  side: number
  column: number
  field: Field
  onReady: (send: () => void) => void
}) => {
  const lastOwn = () => {
    const own = props.talk.messages().filter((m) => m.mine && m.seq > 0 && !m.deleted && !m.happened && !m.app)
    return own[own.length - 1]
  }
  createEffect(() => {
    // Nobody is heard where nothing can be sent.
    if (props.conversation && !canWrite(props.conversation)) props.field.recorder.drop()
  })
  return (
    <>
      <ToLatest talk={props.talk} side={props.side} />
      <Show when={props.conversation} keyed={false}>
        {(now) => (
          <Show when={canWrite(now())} fallback={<Closed conversation={now()} side={props.side} />}>
            <Composer
              conversation={now()}
              thread={props.thread}
              side={fieldSide(props.side)}
              column={props.column}
              of={props.field}
              onSent={props.talk.wrote}
              lastOwn={lastOwn}
              onReady={props.onReady}
            />
          </Show>
        )}
      </Show>
    </>
  )
}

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
  /** The conversations, for a phone that stands half open: under the field. */
  list?: () => JSX.Element
}) {
  /** The thread that stands beside it. */
  const [thread, setThread] = createSignal<{ message: string; at?: string } | null>(null)
  const side = () => sides(!!props.beside, !!thread())
  /** Its own head, as the list has one: over it are neither the app's bar nor the way back. */
  const hasHead = () => !!props.beside && hasHeads()
  /** There the title has the menu, and the button what the title has on a phone: open or not, it stays as it was. */
  const isDesk = () => hasHead() && isComputer()
  const c = createMemo(() => conversation(props.id))
  const talk = useTalk(props.id, null, c()?.unread ? (c()?.seen ?? 0) : 0, props.at ?? takeShown(props.id))
  createEffect(() => {
    // A link opens what it names in the first page, not in one over a list.
    const message = props.at ? null : takeShown(props.id)
    if (message) void talk.show(message)
  })
  const again = () => {
    if (props.onAgain) props.onAgain()
    else setOpen(props.id)
  }
  const field = useField(props.id, props.id, again, () => false)
  /** What sends what is written: here, and in the field that was written in last. */
  let own = () => {}
  let sends = () => {}
  const close = () => {
    setThread(null)
    sends = own
  }
  createEffect(() => void setAside(!!thread()))
  onCleanup(() => void setAside(false))
  createEffect(() => {
    const now = thread()
    if (!now || hasRoom()) return
    // The window got narrower: it goes on over the conversation, with what stands in its field.
    close()
    void iii.nav.push('thread', { conversation: props.id, ...now })
  })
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
    const many = `${now.people.length} ${now.people.length === 1 ? 'person' : 'people'}`
    return now.topic || (now.kind === 'private' ? `Private, ${many}` : many)
  }
  const details = () => {
    const one = other()
    if (one) showPerson(one.name)
    else if (c()) void iii.nav.push('details', { conversation: props.id })
  }
  let more: NodeRef | undefined
  const { show, sheets } = useConversationMenu({ shown: true, left: props.onLeft })
  const menu = () => {
    const now = c()
    if (now) void show(now, more)
  }
  const bookmarks = useBookmarks(c)
  const title = () => {
    const now = c()
    return now ? `${now.kind === 'direct' ? '' : '#'}${now.title}` : 'Conversation'
  }
  const Picture = (p: { size: number }) => {
    const look = () => {
      const now = c()
      return now ? lookOf(now, p.size) : NO_LOOK
    }
    return (
      <Avatar
        testTag="header-face"
        visible={!!c()}
        a11yLabel={isDesk() ? 'More' : other() ? `About ${other()?.display_name}` : 'Details'}
        name={look().who}
        image={look().face}
        icon={look().icon}
        hue={look().icon ? 'teal' : 'none'}
        shape={look().shape}
        status={dot(other())}
        size={p.size}
        alignSelf="center"
        // An older app's title takes no press: on a phone what stands beside it does, and the menu has a button.
        onPress={() => (isDesk() ? menu() : details())}
      />
    )
  }
  const Buttons = () => (
    <>
      <IconButton
        testTag="search-here"
        icon="search"
        label="Search in this conversation"
        visible={!!c()}
        onPress={() => void iii.nav.push('search', { in: props.id })}
      />
      <IconButton
        testTag="conversation-menu"
        ref={(node) => {
          more = node
        }}
        icon={isDesk() ? 'panel-right' : 'ellipsis'}
        label={isDesk() ? 'Details' : 'More'}
        visible={!!c()}
        onPress={() => (isDesk() ? details() : menu())}
      />
    </>
  )
  const Talks = () => (
    <>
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
            column={columnWidth(!!props.beside, !!thread())}
            conversation={c()}
            writable={writable()}
            under={field.stands()}
            onEdit={field.edit}
            onThread={
              props.beside && hasRoom()
                ? (message, at) => {
                    setThread({ message, ...(at ? { at } : {}) })
                  }
                : undefined
            }
          />
        )}
      </Show>
    </>
  )
  const Below = () => (
    <Foot
      talk={talk}
      conversation={c()}
      thread={null}
      side={side()}
      column={columnWidth(!!props.beside, !!thread())}
      field={field}
      onReady={(send) => {
        own = sends = send
      }}
    />
  )
  return (
    <Page
      testTag="conversation"
      weight={1}
      shortcuts={writable() ? SEND : []}
      onShortcut={() => sends()}
      title={title()}
      subtitle={under(talk, subtitle())}
      topBar={!hasHead()}
      onPress={c() ? details : undefined}
      leading={
        <Show when={!hasHead()}>
          <Picture size={32} />
        </Show>
      }
      actions={
        <Show when={!hasHead()}>
          <Buttons />
        </Show>
      }
      top={<Show when={!hasHead()}>{bookmarks.bar()}</Show>}
      bottom={
        <Show when={!hasHead()}>
          <Below />
        </Show>
      }
    >
      <Show when={hasHead()} fallback={<Talks />}>
        <Row weight={1} gap={0} align="stretch">
          <Column weight={1} gap={0}>
            {/* Half open and standing, what is said is on the upper half, and what one does on the lower. */}
            <Column testTag="above" weight={edge() ? null : 1} height={edge()?.at ?? null} gap={0}>
              <Head
                testTag="conversation-title"
                title={title()}
                subtitle={under(talk, subtitle())}
                leading={<Picture size={36} />}
                onTitle={() => (isDesk() ? menu() : details())}
                sides={isOpened() ? [14, 8] : [24, 14]}
              >
                <Buttons />
              </Head>
              {bookmarks.bar()}
              <Talks />
            </Column>
            <Show when={edge()}>{(at) => <Spacer size={at().size} />}</Show>
            <Below />
            <Show when={edge()}>
              <Divider />
              {props.list?.()}
            </Show>
          </Column>
          <Show when={thread()} keyed>
            {(now: { message: string; at?: string }) => (
              <>
                <Between />
                <Beside
                  conversation={props.id}
                  message={now.message}
                  at={now.at}
                  onClose={close}
                  onReady={(send) => {
                    sends = send
                  }}
                />
              </>
            )}
          </Show>
        </Row>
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

/** "Ana, Caio, Dani and Bia" */
function namesIn(messages: readonly Message[]): string {
  const all = [...new Map(messages.map((m) => [m.person.name, firstName(m.person.display_name)])).values()]
  const shown = all.length > 4 ? [...all.slice(0, 3), `${all.length - 3} others`] : all
  return shown.length < 2 ? shown.join('') : `${shown.slice(0, -1).join(', ')} and ${shown[shown.length - 1]}`
}

/** A thread, on a page of its own or in the column beside its conversation. */
function useThread(id: string, root: string, at: string | undefined, moves = () => false) {
  const c = createMemo(() => conversation(id))
  const talk = useTalk(id, root, 0, at ?? null)
  const field = useField(root, id, () => void iii.nav.push('thread', { conversation: id, message: root }), moves)
  const writable = () => {
    const now = c()
    return !!now && canWrite(now)
  }
  const subtitle = () => {
    const now = c()
    const place = now && now.kind !== 'direct' ? `in #${now.title}` : ''
    return under(talk, joined(', ', namesIn(talk.messages()), place))
  }
  const Said = (p: { side: number; column: number; narrow?: boolean }) => (
    <Show when={talk.place()} keyed>
      {(_) => (
        <Messages
          talk={talk}
          thread
          side={p.side}
          column={p.column}
          narrow={p.narrow}
          conversation={c()}
          writable={writable()}
          under={field.stands()}
          onEdit={field.edit}
        />
      )}
    </Show>
  )
  const Below = (p: { side: number; column: number; onReady: (send: () => void) => void }) => (
    <Foot
      talk={talk}
      conversation={c()}
      thread={root}
      side={p.side}
      column={p.column}
      field={field}
      onReady={p.onReady}
    />
  )
  return { writable, subtitle, Said, Below }
}

function Beside(props: {
  conversation: string
  message: string
  at?: string
  onClose: () => void
  onReady: (send: () => void) => void
}) {
  const { subtitle, Said, Below } = useThread(
    props.conversation,
    props.message,
    props.at,
    // Without room beside the conversation a page over it is on its way.
    () => !hasRoom(),
  )
  return (
    <Column testTag="beside" width={threadWidth()} gap={0}>
      <Head testTag="thread-title" title="Replies" subtitle={subtitle()} sides={[20, 8]}>
        <IconButton testTag="close-thread" icon="x" label="Close the thread" onPress={props.onClose} />
      </Head>
      <Said side={18} column={threadWidth()} narrow />
      <Below side={10} column={threadWidth()} onReady={props.onReady} />
    </Column>
  )
}

export function ThreadPage(props: { params: JsonObject }) {
  const { conversation: id, message, at } = props.params
  const { writable, subtitle, Said, Below } = useThread(
    String(id),
    String(message),
    typeof at === 'string' ? at : undefined,
  )
  let sends = () => {}
  return (
    <Page
      testTag="thread"
      shortcuts={writable() ? SEND : []}
      onShortcut={() => sends()}
      title="Replies"
      subtitle={subtitle()}
      bottom={
        <Below
          side={sides(false)}
          column={columnWidth(false)}
          onReady={(send) => {
            sends = send
          }}
        />
      }
    >
      <Said side={sides(false)} column={columnWidth(false)} />
    </Page>
  )
}
