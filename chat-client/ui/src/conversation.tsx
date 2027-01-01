import {
  Button,
  DropdownMenu,
  DropdownMenuTrigger,
  EmptyState,
  Skeleton,
  StatusPanel,
  useConfirm,
} from '@iii-dev/console-ui'
import {
  Archive,
  ArrowDown,
  BadgeCheck,
  Ellipsis,
  Hash,
  Laptop,
  Lock,
  MessageCircle,
  PanelRight,
  Search,
  ShieldAlert,
  Upload,
  Users,
  VolumeX,
  X,
} from '@iii-workers/icons'
import {
  Fragment,
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { GiveDialog, TicketDialog } from './agents'
import type { Conversation as ConversationInfo, Message, PersonRef } from './api'
import { askingOf } from './ask'
import { canWriteIn } from './away'
import { ActButton, Avatar, namesOf, Tile, useGoes } from './bits'
import { BookmarksBar, BookmarksRefused } from './bookmarks'
import { Composer, type ComposerHandle, editMessage } from './composer'
import { ConversationMenu, useConversationMenu } from './conversation-menu'
import { Glyph } from './custom'
import { DayLine } from './days'
import { besides, getDraft, setDraft, useDraft } from './drafts'
import { leftOf, NEAR_END, type Stands, standsAt, unfolds } from './end'
import { ForwardDialog, WentTo } from './forward'
import { Head, HeadButton } from './head'
import { MessageRow } from './message'
import type { MessageActions } from './message-actions'
import { useChat } from './model'
import { follows, lastSeq, newSince, sameDay } from './order'
import { isNotes, presence } from './people'
import type { Went } from './places'
import { placesFor } from './query'
import { useRows } from './rows'
import { say } from './say'
import { type Side, useScreen } from './screen'
import { shortTitle, whoWrote } from './short'
import { Words } from './taken-out'
import { Topic } from './topic'

/** What a message's buttons do, the same in a conversation and in a thread. */
export function useActions(thread: string | null, focus: () => void, onUnread?: () => void) {
  const { model, act, openThread, status } = useScreen()
  const { confirm, dialog } = useConfirm()
  const [handing, setHanding] = useState<{ to: 'agent' | 'ticket'; message: Message } | null>(null)
  const agents = status.can.agents
  const tickets = useChat(model, (s) => s.kinds.some((k) => k.kind === 'ticket' && k.ready))
  const [forwarding, setForwarding] = useState<Message | null>(null)
  const [went, setWent] = useState<Went | null>(null)
  useGoes(went, () => setWent(null))
  const actions = useMemo((): MessageActions => {
    const both: MessageActions = {
      react: (m, emoji, on) => void act(() => model.call('message::react', { message: m.id, emoji, on })),
      // Of what was passed on only the note is one's own.
      edit: (m) => editMessage(thread ?? m.conversation, m.forward ? { ...m, said: m.forward.note } : m),
      takeBack: async (m, again) => {
        const place = thread ?? m.conversation
        const taken = await act(async () => {
          // Without room for its cards it stays where it is.
          if (again) besides(m.things, getDraft(place).things)
          await model.discard(m)
        })
        if (!taken || !again) return
        // Before what was begun since, which goes without a question when it has one of its own.
        setDraft(place, (d) => ({
          ...d,
          text: [m.said, d.text].filter(Boolean).join('\n\n'),
          ask: d.ask ?? askingOf(m),
          things: besides(m.things, d.things),
        }))
        focus()
      },
      remove: async (m) => {
        const yes = await confirm({
          title: 'Delete this message?',
          description:
            'It is deleted for everyone, with its files. Copies that somebody forwarded stay where they are. This cannot be undone.',
          confirmLabel: 'Delete',
          tone: 'danger',
        })
        if (yes) await act(() => model.call('message::delete', { message: m.id }))
        focus()
      },
      quote: async (m) => {
        await act(async () => {
          const { text } = await model.call<{ text: string }>('message::quote', { message: m.id })
          const after = (words: string) => (words.trim() ? `${words.trimEnd()}\n\n${text}` : text)
          setDraft(thread ?? m.conversation, (d) =>
            d.editing
              ? { ...d, editing: { ...d.editing, text: after(d.editing.text) } }
              : { ...d, text: after(d.text) },
          )
        })
        focus()
      },
      // Once the menu is away: it would take the focus back.
      forward: (m) => void setTimeout(() => setForwarding(m)),
      ...(agents ? { give: (m) => void setTimeout(() => setHanding({ to: 'agent', message: m })) } : {}),
      ...(tickets ? { ticket: (m) => void setTimeout(() => setHanding({ to: 'ticket', message: m })) } : {}),
    }
    if (thread) return both
    return {
      ...both,
      // An answer that stands here, too, is answered where it was given.
      reply: (m) => (m.thread ? openThread(m.thread, m.id) : openThread(m.id)),
      unread: (m) => {
        onUnread?.()
        void act(() => model.unreadFrom(m))
      },
    }
  }, [model, act, openThread, confirm, focus, thread, onUnread, agents, tickets])
  const handed = () => {
    setHanding(null)
    focus()
  }
  return {
    actions,
    dialog: (
      <>
        {dialog}
        {handing?.to === 'agent' ? <GiveDialog message={handing.message} onClose={handed} /> : null}
        {handing?.to === 'ticket' ? (
          <TicketDialog message={handing.message} onClose={handed} place={thread ?? handing.message.conversation} />
        ) : null}
        {forwarding ? (
          <ForwardDialog
            message={forwarding}
            onClose={(to) => {
              setForwarding(null)
              setWent(to)
              focus()
            }}
          />
        ) : null}
      </>
    ),
    went: <WentTo went={went} />,
  }
}

/** Whether somebody looks at this tab now. */
export function useLooking(visible: boolean): boolean {
  const [focused, setFocused] = useState(() => document.hasFocus() && document.visibilityState === 'visible')
  useEffect(() => {
    const look = () => setFocused(document.hasFocus() && document.visibilityState === 'visible')
    window.addEventListener('focus', look)
    window.addEventListener('blur', look)
    document.addEventListener('visibilitychange', look)
    return () => {
      window.removeEventListener('focus', look)
      window.removeEventListener('blur', look)
      document.removeEventListener('visibilitychange', look)
    }
  }, [])
  return visible && focused
}

/** After the last message, where what they write will stand. */
export function Typing({ id, among }: { id: string; among: readonly PersonRef[] }) {
  const { model } = useScreen()
  const typing = useChat(
    model,
    useCallback((s) => s.typing[id], [id]),
  )
  // Who was taken out of the conversation while they wrote writes nothing in it.
  const people = typing?.map((t) => t.person).filter((p) => among.some((q) => q.name === p.name)) ?? []
  return (
    <div aria-live="polite" className="tc-typing">
      {people.length > 0 ? (
        <>
          <span aria-hidden className="tc-typing__dots">
            <i />
            <i />
            <i />
          </span>
          {`${namesOf(people)} ${people.length === 1 ? 'is' : 'are'} writing`}
        </>
      ) : null}
    </div>
  )
}

/** A file dragged over the conversation is meant for it. */
function useDrop(composer: RefObject<ComposerHandle | null>, enabled: boolean) {
  const [over, setOver] = useState(false)
  const depth = useRef(0)
  // What is over a dialog is the dialog's: for React it stands in here, too.
  const carries = (e: React.DragEvent) =>
    enabled && e.dataTransfer.types.includes('Files') && e.currentTarget.contains(e.target as Node)
  return {
    over,
    handlers: {
      onDragEnter: (e: React.DragEvent) => {
        if (!carries(e)) return
        e.preventDefault()
        depth.current++
        setOver(true)
      },
      onDragOver: (e: React.DragEvent) => {
        if (!carries(e)) return
        e.preventDefault()
        e.dataTransfer.dropEffect = 'copy'
      },
      onDragLeave: (e: React.DragEvent) => {
        if (!carries(e)) return
        depth.current = Math.max(0, depth.current - 1)
        if (depth.current === 0) setOver(false)
      },
      onDrop: (e: React.DragEvent) => {
        if (!carries(e)) return
        e.preventDefault()
        e.stopPropagation()
        depth.current = 0
        setOver(false)
        composer.current?.addFiles([...e.dataTransfer.files])
      },
    },
  }
}

export function DropHint({ over }: { over: boolean }) {
  return over ? (
    <div className="tc-drop">
      <Upload size={16} /> Drop to attach
    </div>
  ) : null
}

export function KindGlyph({ conversation: c, size = 16 }: { conversation: ConversationInfo; size?: number }) {
  if (c.kind === 'direct') return c.people.length > 2 ? <Users size={size} /> : <MessageCircle size={size} />
  return c.kind === 'private' ? <Lock size={size} /> : <Hash size={size} />
}

/** Before a conversation's name: the face of the other one, else what it is. */
export function TalkFace({ conversation: c }: { conversation: ConversationInfo }) {
  const { me } = useScreen()
  if (c.kind === 'direct' && c.people.length <= 2)
    return <Avatar person={c.people.find((p) => p.name !== me?.name) ?? c.people[0]} />
  return (
    <Tile own>
      <KindGlyph conversation={c} size={18} />
    </Tile>
  )
}

/** Under a conversation's name: what it is for, else who is in it or how the other one is. */
function About({ conversation: c }: { conversation: ConversationInfo }) {
  const { me, people, status } = useScreen()
  if (c.topic) return <Topic text={c.topic} />
  const all = `${c.people.length} ${c.people.length === 1 ? 'person' : 'people'}`
  if (c.kind !== 'direct') return c.kind === 'private' ? `Private, ${all}` : all
  const other = c.people.find((p) => p.name !== me?.name)
  if (!other) return 'Only you can read it'
  if (c.people.length > 2) return `Private, ${all}`
  const person = people.find((p) => p.name === other.name)
  if (person?.status)
    return (
      <>
        <span aria-hidden>
          <Glyph emoji={person.status.emoji} />
        </span>{' '}
        {person.status.text}
      </>
    )
  const here = presence(person, status.can.people)
  return [person?.title, here && (here === 'active' ? 'Active' : 'Away')].filter(Boolean).join(', ') || `@${other.name}`
}

const NewLine = () => (
  <div className="tc-day" data-new-line="">
    New messages
  </div>
)

function LoadingMessages() {
  return (
    <div aria-hidden className="tc-loading">
      {[62, 38, 74, 50, 30].map((width) => (
        <div className="tc-loading__row" key={width}>
          <Skeleton className="tc-loading__avatar" />
          <div>
            <Skeleton className="tc-loading__name" />
            <Skeleton className="tc-loading__text" style={{ width: `${width}%` }} />
          </div>
        </div>
      ))}
    </div>
  )
}

export function Conversation({
  conversation: c,
  visible,
  beside,
  onBack,
}: {
  conversation: ConversationInfo
  visible: boolean
  /** What stands beside it. */
  beside: Side['is'] | null
  /** On a narrow screen: back to the list. */
  onBack?: () => void
}) {
  const screen = useScreen()
  const { model, me, people, status, show, act, openPerson, narrow, search } = screen
  const menu = useConversationMenu({ open: true })
  const talk = useChat(
    model,
    useCallback((s) => s.talks[c.id], [c.id]),
  )
  const { editing } = useDraft(c.id)
  const [atEnd, setAtEnd] = useState(true)
  /** The last message that was there when the person left the end of the list: what came after it is new below. */
  const [left, setLeft] = useState(0)
  const [flash, setFlash] = useState<string | null>(null)
  /** "Mark unread" holds until the person comes back to the conversation. */
  const kept = useRef(false)
  const list = useRef<HTMLDivElement>(null)
  const inner = useRef<HTMLDivElement>(null)
  const rows = useRows(list)
  const composer = useRef<ComposerHandle>(null)
  const looking = useLooking(visible)
  const canWrite = canWriteIn(c)
  const drop = useDrop(composer, canWrite && !editing)
  const { actions, dialog, went } = useActions(
    null,
    useCallback(() => composer.current?.focus(), []),
    useCallback(() => {
      kept.current = true
    }, []),
  )

  const messages = talk?.messages ?? []
  const first = messages[0]?.id
  const last = messages.at(-1)
  const loaded = !!talk && (messages.length > 0 || !talk.loading)

  /* where the list stands */

  const view = useRef({
    first: undefined as string | undefined,
    last: undefined as string | undefined,
    height: 0,
    top: 0,
    room: 0,
    stick: true,
    placed: false,
    /** Newer ones were still to be read on: what comes then was there before. */
    more: false,
  })

  const toEnd = useCallback((smooth = false) => {
    const element = list.current
    if (!element) return
    view.current.stick = true
    element.scrollTo({ top: element.scrollHeight, behavior: smooth ? 'smooth' : 'instant' })
  }, [])

  const focusOn = talk?.focus
  const newAfter = talk?.newAfter ?? 0
  // The place is set before the eye sees the list: at what is new, else at the end; and it holds when older ones come.
  useLayoutEffect(() => {
    const element = list.current
    if (!element || !loaded) return
    const v = view.current
    if (!v.placed) {
      v.placed = true
      const line = element.querySelector<HTMLElement>('[data-new-line]')
      if (line && !focusOn) {
        element.scrollTop = line.offsetTop - 80
        v.stick = leftOf(element) < NEAR_END
        setAtEnd(v.stick)
      } else if (!focusOn) toEnd()
    } else if (v.first !== first && v.last === last?.id) {
      element.scrollTop = v.top + (element.scrollHeight - v.height)
    } else if (v.stick) toEnd()
    if (v.stick || v.more || !v.last) setLeft(lastSeq(messages))
    v.more = !!talk?.moreAfter
    v.first = first
    v.last = last?.id
    v.height = element.scrollHeight
    v.top = element.scrollTop
  }, [loaded, messages, first, last, talk?.moreAfter, focusOn, toEnd])
  const below = atEnd ? 0 : newSince(messages, left)

  // Pictures and long replies change the height after they were placed.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the observed element is there once the list was read
  useEffect(() => {
    const [outer, content] = [list.current, inner.current]
    if (!outer || !content) return
    const watch = new ResizeObserver(() => {
      // All of it is on screen: that is its end, too, though nobody scrolled there.
      if (outer.scrollHeight <= outer.clientHeight && !view.current.more) {
        view.current.stick = true
        setAtEnd(true)
      }
      if (view.current.stick) outer.scrollTop = outer.scrollHeight
      else if (leftOf(outer) >= NEAR_END) setAtEnd(false)
      view.current.height = outer.scrollHeight
      view.current.room = outer.clientHeight
    })
    watch.observe(content)
    watch.observe(outer)
    return () => watch.disconnect()
  }, [loaded])

  const focusId = focusOn?.id
  const focusN = focusOn?.n
  // biome-ignore lint/correctness/useExhaustiveDependencies: `focusN` asks for the same message once more
  useEffect(() => {
    if (!focusId || !loaded) return
    const row = list.current?.querySelector<HTMLElement>(`[data-message="${CSS.escape(focusId)}"]`)
    if (!row) return
    view.current.stick = false
    row.scrollIntoView({ block: 'center' })
    setFlash(focusId)
    const timer = setTimeout(() => setFlash(null), 2_400)
    return () => clearTimeout(timer)
  }, [focusId, focusN, loaded])

  const [reading, setReading] = useState<string | null>(null)
  const more = async (side: 'before' | 'after') => {
    try {
      await model.more(c.id, side)
      setReading(null)
    } catch (error) {
      setReading(say(error))
    }
  }
  const onScroll = () => {
    const element = list.current
    if (!element || !talk) return
    const { back, ...now } = standsAt(element, view.current)
    const left = leftOf(element)
    const end = now.stick && !talk.moreAfter
    Object.assign(view.current, now, { stick: end })
    if (back && end) return toEnd()
    setAtEnd(end)
    if (element.scrollTop < 400 && talk.moreBefore && !talk.loading && !reading) void more('before')
    if (left < 400 && talk.moreAfter && !talk.loading && !reading) void more('after')
  }

  /* what was read */

  const unread = c.unread
  useEffect(() => {
    if (looking && atEnd && loaded && !talk?.moreAfter && unread > 0 && !kept.current) model.read(c.id)
  }, [looking, atEnd, loaded, talk?.moreAfter, unread, model, c.id])
  useEffect(() => (looking ? model.watch(c.id) : undefined), [looking, model, c.id])
  useEffect(() => {
    if (matchMedia('(pointer: fine)').matches) composer.current?.focus()
  }, [])

  const newLine = messages.find((m) => m.seq > newAfter && !m.mine && !m.happened)
  const lastOwn = useCallback(
    () =>
      [...(model.state.talks[c.id]?.messages ?? [])]
        .reverse()
        .find((m) => m.mine && m.seq > 0 && !m.deleted && !m.happened),
    [model, c.id],
  )
  /** The other one, between two. */
  const two = c.kind === 'direct' && c.people.length === 2 ? c.people.find((p) => p.name !== me?.name) : undefined
  /** What the search is asked to look only here. Of several people nothing short could stand for them. */
  const [place] = placesFor([c], me?.name ?? '', '')
  const within = place?.filter
  /** The chat made it with the team. Its day, as its time, would say that the person began their notes then. */
  const made = (m: Message) => isNotes(c) && !!m.happened

  let body: ReactNode
  if (!loaded) body = <LoadingMessages />
  else if (talk?.error) {
    body = (
      <div className="tc-fill">
        <StatusPanel
          action={
            <Button onClick={() => void model.open(c.id)} size="sm" variant="secondary">
              Try again
            </Button>
          }
          detail={talk.error}
          headline="These messages could not be read"
          variant="alert"
        />
      </div>
    )
  } else {
    body = (
      <>
        {talk?.moreBefore ? (
          <div className="tc-more">
            {reading ? (
              <Button onClick={() => void more('before')} size="sm" variant="secondary">
                Could not read earlier messages. Try again
              </Button>
            ) : (
              'Reading earlier messages…'
            )}
          </div>
        ) : (
          <Beginning conversation={c} />
        )}
        {messages.length > 0 ? rows.before : null}
        {messages.map((m, i) => {
          const before = messages[i - 1]
          const day = !made(m) && (!before || made(before) || !sameDay(before.at, m.at))
          return (
            <Fragment key={m.id}>
              {day ? <DayLine at={m.at} conversation={c.id} /> : null}
              {m === newLine ? <NewLine /> : null}
              <MessageRow
                actions={actions}
                canWrite={canWrite}
                grouped={!day && m !== newLine && follows(before, m)}
                highlighted={flash === m.id || editing?.message.id === m.id}
                message={m}
              />
            </Fragment>
          )
        })}
        {messages.length > 0 ? rows.after : null}
      </>
    )
  }

  return (
    <section aria-label={c.kind === 'direct' ? c.title : `#${c.title}`} className="tc-talk" {...drop.handlers}>
      {dialog}
      {menu.dialogs}
      <Head
        back={onBack ? { label: 'Back to conversations', onClick: onBack } : undefined}
        glyph={<TalkFace conversation={c} />}
        level="h1"
        marks={
          <>
            {two && people.some((p) => p.verified && p.name === two.name) ? (
              <BadgeCheck aria-label="You compared your safety numbers" size={16} />
            ) : null}
            {c.muted ? <VolumeX aria-label="Muted" size={16} /> : null}
          </>
        }
        menu={{
          label: 'What can be done with this conversation',
          content: <ConversationMenu inHead on={menu.on(c)} />,
        }}
        sub={<About conversation={c} />}
        title={c.kind === 'direct' ? shortTitle(c, me?.name, people) : `#${c.title}`}
      >
        {within ? (
          <HeadButton label="Search in it" onClick={() => search(within)}>
            <Search size={18} />
          </HeadButton>
        ) : null}
        {narrow ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <HeadButton label="More about this conversation">
                <Ellipsis size={18} />
              </HeadButton>
            </DropdownMenuTrigger>
            <ConversationMenu align="end" on={menu.on(c)} />
          </DropdownMenu>
        ) : (
          <HeadButton
            aria-expanded={beside === (two ? 'person' : 'details')}
            label={two ? `About ${two.display_name}` : 'Details'}
            onClick={() => {
              if (beside === (two ? 'person' : 'details')) show(null)
              else if (two) openPerson(two.name)
              else show({ is: 'details' })
            }}
          >
            <PanelRight size={18} />
          </HeadButton>
        )}
      </Head>
      <BookmarksBar conversation={c} />
      <BookmarksRefused conversation={c} key={c.bookmarks_refused?.reason ?? ''} />
      <div
        className="tc-list"
        onClickCapture={(e) => {
          if (unfolds(e.target)) view.current.stick = false
        }}
        onScroll={onScroll}
        ref={list}
        role="log"
        {...rows.handlers}
      >
        <div className="tc-list__inner" ref={inner}>
          {body}
          {canWrite && loaded && !talk?.moreAfter ? <Typing among={c.people} id={c.id} /> : null}
        </div>
      </div>
      <div className="tc-foot">
        {!atEnd && loaded && messages.length > 0 ? (
          <Button
            className="tc-to-end"
            onClick={() => {
              kept.current = false
              if (talk?.moreAfter) {
                view.current.placed = false
                void model.latest(c.id)
              } else toEnd(true)
            }}
            size="sm"
            type="button"
            variant={below > 0 ? 'primary' : 'secondary'}
          >
            <ArrowDown size={16} />
            {below > 0 ? `${below} new ${below === 1 ? 'message' : 'messages'}` : 'Latest messages'}
          </Button>
        ) : null}
        {went}
        {canWrite ? (
          <Composer
            conversation={c}
            key={c.id}
            lastOwn={lastOwn}
            onSent={() => {
              kept.current = false
              if (talk?.moreAfter) {
                view.current.placed = false
                void model.latest(c.id)
              } else toEnd()
            }}
            ref={composer}
          />
        ) : (
          <CannotWrite conversation={c} online={status.online} onAct={act} />
        )}
      </div>
      <DropHint over={drop.over} />
    </section>
  )
}

/** The start of a conversation says what it is and what to do first. */
function Beginning({ conversation: c }: { conversation: ConversationInfo }) {
  const { me, show, people } = useScreen()
  const others = c.people.filter((p) => p.name !== me?.name)
  const locked =
    c.locked > 0 ? (
      <p>
        {c.locked === 1 ? 'One earlier message' : `${c.locked} earlier messages`} can't be opened here: encrypted before
        you or this machine could read them.
      </p>
    ) : null
  if (c.kind === 'direct') {
    return (
      <div className="tc-beginning">
        {others.length > 1 ? (
          <Tile own size="lg">
            <Users size={24} />
          </Tile>
        ) : (
          <Avatar person={others[0] ?? c.people[0]} size="lg" />
        )}
        <h2>{c.title}</h2>
        <p>
          {others.length === 0
            ? 'A place for your own notes and files. Only your machines can read it.'
            : `This is between you and ${namesOf(others, 12)}. It is encrypted on your machines: the server cannot read it.`}
        </p>
        {locked}
      </div>
    )
  }
  const alone = c.people.length === 1 && people.filter((p) => p.active).length === 1
  return (
    <div className="tc-beginning">
      <Tile own size="lg">
        <KindGlyph conversation={c} size={24} />
      </Tile>
      <h2>#{c.title}</h2>
      <p>
        {c.main
          ? 'Everyone on the team is here.'
          : c.kind === 'private'
            ? 'Only the people added to this channel can see it. It is encrypted on your machines: the server cannot read it.'
            : 'Everyone on the team can find, read and join this channel.'}
      </p>
      {locked}
      {alone ? (
        <Button onClick={() => show({ is: 'team' })} size="sm" variant="secondary">
          Invite your team
        </Button>
      ) : null}
    </div>
  )
}

function CannotWrite({
  conversation: c,
  online,
  onAct,
}: {
  conversation: ConversationInfo
  online: boolean
  onAct: (what: () => Promise<unknown>) => Promise<boolean>
}) {
  const { model, people, openPerson, outside, letIn, show } = useScreen()
  const [busy, setBusy] = useState(false)
  if (outside) {
    return (
      <StatusPanel
        action={
          <Button onClick={letIn} size="sm" variant="secondary">
            Let it in
          </Button>
        }
        className="tc-closed tc-told"
        headline={c.blocked}
        icon={<Laptop size={16} />}
      />
    )
  }
  if (c.archived) {
    // Who may, as its details offer it.
    const may = c.member && c.kind !== 'direct' && !c.main
    return (
      <StatusPanel
        action={
          may ? (
            <ActButton
              disabled={!online}
              onAct={() => onAct(() => model.call('conversation::update', { conversation: c.id, archived: false }))}
              size="sm"
              variant="secondary"
            >
              Restore
            </ActButton>
          ) : undefined
        }
        className="tc-closed tc-told"
        detail={
          <>
            It can be read, not written in.
            <Words conversation={c} model={model} show={show} />
          </>
        }
        headline="This channel is archived"
        icon={<Archive size={16} />}
      />
    )
  }
  if (!c.member) {
    return (
      <StatusPanel
        action={
          <Button
            disabled={busy || !online}
            onClick={async () => {
              setBusy(true)
              await onAct(() => model.call('conversation::join', { conversation: c.id }))
              setBusy(false)
            }}
            size="sm"
            variant="primary"
          >
            Join channel
          </Button>
        }
        className="tc-closed tc-told"
        detail="Join it to write and to be told of new messages."
        headline={`You are reading #${c.title}`}
      />
    )
  }
  const changed = people.find((p) => p.key_changed && c.people.some((q) => q.name === p.name))
  return (
    <StatusPanel
      action={
        changed ? (
          <Button onClick={() => openPerson(changed.name)} size="sm" variant="secondary">
            Check it
          </Button>
        ) : null
      }
      className="tc-closed tc-told"
      headline={c.blocked}
      icon={<ShieldAlert size={16} />}
      variant="warn"
    />
  )
}

export function Thread({
  opened,
  visible,
  onClose,
}: {
  /** Once for every time it is opened: with an answer it asks for that one to be shown. */
  opened: { id: string; message?: string }
  visible: boolean
  onClose: () => void
}) {
  const { id } = opened
  const { model, conversations, people, narrow } = useScreen()
  const thread = useChat(
    model,
    useCallback((s) => s.threads[id], [id]),
  )
  const { editing } = useDraft(id)
  const [atEnd, setAtEnd] = useState(true)
  const list = useRef<HTMLDivElement>(null)
  const inner = useRef<HTMLDivElement>(null)
  const view = useRef<Stands>({ stick: true, room: 0, height: 0, top: 0 })
  const rows = useRows(list)
  const composer = useRef<ComposerHandle>(null)
  const looking = useLooking(visible)
  const { actions, dialog, went } = useActions(
    id,
    useCallback(() => composer.current?.focus(), []),
  )
  const c = conversations.find((x) => x.id === thread?.root?.conversation)
  const canWrite = !!c && c.member && !c.archived && !c.blocked && !thread?.root?.deleted
  const drop = useDrop(composer, canWrite && !editing)

  useEffect(() => {
    void model.openThread(id)
    return () => model.closeThread(id)
  }, [model, id])
  useEffect(() => (looking ? model.watch(id) : undefined), [looking, model, id])
  // The field is there once it is known what the thread is about.
  useEffect(() => {
    if (canWrite && matchMedia('(pointer: fine)').matches) composer.current?.focus()
  }, [canWrite])
  const unread = thread?.root?.replies?.unread ?? 0
  const read = !!thread && !thread.loading
  useEffect(() => {
    if (looking && atEnd && read && unread > 0) model.readThread(id)
  }, [looking, atEnd, read, unread, model, id])
  const ready = !!thread && !(thread.loading && thread.replies.length === 0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: the elements are there once the thread was read
  useEffect(() => {
    const [outer, content] = [list.current, inner.current]
    if (!outer || !content) return
    const watch = new ResizeObserver(() => {
      if (view.current.stick) outer.scrollTop = outer.scrollHeight
      else if (leftOf(outer) >= NEAR_END) setAtEnd(false)
      const { stick } = view.current
      view.current = { stick, room: outer.clientHeight, height: outer.scrollHeight, top: outer.scrollTop }
    })
    watch.observe(content)
    watch.observe(outer)
    return () => watch.disconnect()
  }, [ready])

  const [flash, setFlash] = useState<string | null>(null)
  useEffect(() => {
    if (!opened.message || !ready) return
    const row = list.current?.querySelector<HTMLElement>(`[data-message="${CSS.escape(opened.message)}"]`)
    if (!row) return
    view.current.stick = false
    row.scrollIntoView({ block: 'center' })
    setFlash(opened.message)
    const timer = setTimeout(() => setFlash(null), 2_400)
    return () => clearTimeout(timer)
  }, [opened, ready])

  const root = thread?.root
  const replies = thread?.replies ?? []
  const inIt = root ? whoWrote([root, ...replies], people) : ''
  const newAfter = thread?.newAfter
  const newLine = newAfter == null ? undefined : replies.find((m) => m.seq > newAfter && !m.mine)
  return (
    <section aria-label="Replies" className="tc-side" {...drop.handlers}>
      {dialog}
      <Head
        back={narrow ? { label: 'Back to the conversation', onClick: onClose } : undefined}
        sub={c ? `${inIt ? `${inIt}, in` : 'In'} ${c.kind === 'direct' ? c.title : `#${c.title}`}` : ''}
        title="Replies"
      >
        {narrow ? null : (
          <HeadButton label="Close the replies" onClick={onClose}>
            <X size={18} />
          </HeadButton>
        )}
      </Head>
      <div
        className="tc-list"
        onClickCapture={(e) => {
          if (unfolds(e.target)) view.current.stick = false
        }}
        onScroll={(e) => {
          const el = e.currentTarget
          const { back, ...now } = standsAt(el, view.current)
          view.current = now
          if (back) el.scrollTop = el.scrollHeight
          else setAtEnd(now.stick)
        }}
        ref={list}
        role="log"
        {...rows.handlers}
      >
        <div className="tc-list__inner" ref={inner}>
          {rows.before}
          {root ? (
            <MessageRow actions={actions} canWrite={canWrite} grouped={false} highlighted={false} message={root} />
          ) : null}
          {thread?.error ? (
            <EmptyState
              action={{ label: 'Try again', onClick: () => void model.openThread(id) }}
              compact
              description={thread.error}
              title="This thread could not be read"
            />
          ) : null}
          {!ready && !root ? <LoadingMessages /> : null}
          {replies.map((m, i) => (
            <Fragment key={m.id}>
              {m === newLine ? <NewLine /> : null}
              <MessageRow
                actions={actions}
                canWrite={canWrite}
                grouped={m !== newLine && follows(replies[i - 1], m)}
                highlighted={flash === m.id || editing?.message.id === m.id}
                message={m}
              />
            </Fragment>
          ))}
          {rows.after}
          {c && canWrite && ready ? <Typing among={c.people} id={id} /> : null}
        </div>
      </div>
      <div className="tc-foot">
        {went}
        {c && canWrite ? (
          <Composer
            conversation={c}
            key={id}
            lastOwn={() => [...replies].reverse().find((m) => m.mine && m.seq > 0 && !m.deleted)}
            onSent={() => {
              view.current.stick = true
            }}
            ref={composer}
            thread={id}
          />
        ) : null}
      </div>
      <DropHint over={drop.over} />
    </section>
  )
}
