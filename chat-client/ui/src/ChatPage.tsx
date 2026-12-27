import {
  Button,
  type Host,
  IconButton,
  PageHeader,
  type PageRenderProps,
  PageShell,
  StatusPanel,
} from '@iii-dev/console-ui'
import { useContainerNarrow, usePaneState } from '@iii-dev/console-ui/hooks'
import { CircleAlert, Laptop, MessagesSquare, Users, WifiOff, X } from '@iii-workers/icons'
import { type KeyboardEvent, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { Conversation as ConversationInfo } from './api'
import { Conversation, Thread } from './conversation'
import { NewChannel, NewDirect } from './dialogs'
import { forgetDrafts } from './drafts'
import { type ChatModel, useChat } from './model'
import { listed } from './order'
import { Details, Machines, PersonPanel, Team } from './panels'
import { say } from './say'
import { type Screen, ScreenContext, type Side } from './screen'
import { Setup } from './setup'
import { Sidebar } from './sidebar'
import { Threads } from './threads'

/** Under this the page shows one thing at a time; under the next, a side takes the conversation's place. */
const ONE_COLUMN = 640
const TWO_COLUMNS = 1000

const NONE: readonly ConversationInfo[] = []

/** Where the hands are, a caret is welcome; on a phone it would open the keyboard. */
const typing = () => matchMedia('(pointer: fine)').matches

export function ChatPage({
  host,
  model,
  visible = true,
  tabId = '',
  paneId,
  panelContext,
  onRequestClose,
  commands,
}: { host: Host; model: ChatModel } & Partial<PageRenderProps>) {
  const status = useChat(model, (s) => s.status)
  const problem = useChat(model, (s) => s.problem)
  const connected = useChat(model, (s) => s.connected)
  const recovery = useChat(model, (s) => s.recovery)
  const known = useChat(model, (s) => s.conversations)
  const people = useChat(model, (s) => s.people)
  const conversations = known ?? NONE
  const me = people.find((p) => p.me)

  const { ref: narrowRef, narrow } = useContainerNarrow({ below: ONE_COLUMN })
  const { ref: mediumRef, narrow: medium } = useContainerNarrow({ below: TWO_COLUMNS })
  const body = useCallback(
    (element: HTMLElement | null) => {
      narrowRef(element)
      mediumRef(element)
    },
    [narrowRef, mediumRef],
  )

  const [selected, setSelected] = usePaneState<string | null>(
    `chat-client:conversation:${paneId || tabId || 'page'}`,
    null,
  )
  const [side, setSideState] = useState<Side | null>(null)
  /** On a narrow screen, whether the list is in front. */
  const [listing, setListing] = useState(true)
  const [dialog, setDialog] = useState<'channel' | 'direct' | null>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const root = useRef<HTMLDivElement>(null)
  /** What had the focus before a panel or a dialog took it. */
  const before = useRef<HTMLElement | null>(null)

  useEffect(() => {
    model.onForget = forgetDrafts
  }, [model])

  const remember = useCallback(() => {
    const focused = document.activeElement
    if (focused instanceof HTMLElement && root.current?.contains(focused) && !focused.closest('.tc-side')) {
      before.current = focused
    }
  }, [])
  /** Back to where the person was, else to the field they write in. */
  const comeBack = useCallback(() => {
    requestAnimationFrame(() => {
      if (!typing()) return
      const place = before.current
      before.current = null
      if (place?.isConnected && place.offsetParent) place.focus()
      else root.current?.querySelector<HTMLElement>('.tc-talk textarea')?.focus()
    })
  }, [])
  const setSide = useCallback(
    (next: Side | null) => {
      if (next) remember()
      setSideState(next)
    },
    [remember],
  )
  const closeSide = useCallback(() => {
    setSideState(null)
    comeBack()
  }, [comeBack])
  const openDialog = useCallback(
    (which: 'channel' | 'direct') => {
      remember()
      setDialog(which)
    },
    [remember],
  )
  const closeDialog = () => {
    setDialog(null)
    comeBack()
  }

  const act = useCallback(async (what: () => Promise<unknown>) => {
    setFailure(null)
    try {
      await what()
      return true
    } catch (error) {
      setFailure(say(error))
      return false
    }
  }, [])

  const openConversation = useCallback(
    (id: string, message?: string) => {
      setFailure(null)
      setSelected(id)
      setListing(false)
      setSideState(null)
      before.current = null
      void model.open(id, message)
    },
    [model, setSelected],
  )
  const openDirect = useCallback(
    async (name: string) => {
      const c = await model.call<ConversationInfo>('conversation::open-direct', { people: [name] })
      openConversation(c.id)
    },
    [model, openConversation],
  )
  const openThread = useCallback((id: string) => setSide({ is: 'thread', id }), [setSide])
  const openPerson = useCallback((name: string) => setSide({ is: 'person', name }), [setSide])

  // The conversation of before, else the one everyone is in.
  const ready = status?.stage === 'ready' && !recovery && known !== null
  const current = conversations.find((c) => c.id === selected) ?? conversations.find((c) => c.main) ?? conversations[0]
  const currentId = current?.id
  useEffect(() => {
    if (ready && currentId && !model.state.talks[currentId]) void model.open(currentId)
  }, [ready, currentId, model])

  // A notice, a palette row or another page asks for a conversation.
  const applied = useRef(0)
  useEffect(() => {
    if (!ready || !panelContext || panelContext.id === applied.current) return
    applied.current = panelContext.id
    const wanted = panelContext.context as {
      conversation?: string
      message?: string
      thread?: string | null
      machines?: boolean
    } | null
    if (wanted?.machines) setSide({ is: 'machines' })
    if (typeof wanted?.conversation !== 'string') return
    openConversation(wanted.conversation, wanted.thread ?? wanted.message)
    if (wanted.thread) openThread(wanted.thread)
  }, [ready, panelContext, openConversation, openThread, setSide])

  const search = useCallback(() => {
    setListing(true)
    setSideState((now) => (narrow ? null : now))
    requestAnimationFrame(() => {
      const field = root.current?.querySelector<HTMLInputElement>('[data-chat-search]')
      field?.focus()
      // The next search begins with its own words, not after the last one's.
      field?.select()
    })
  }, [narrow])
  const step = useCallback(
    (by: 1 | -1) => {
      const { channels, directs } = listed(conversations, currentId ?? null)
      const all = [...channels, ...directs]
      const at = all.findIndex((c) => c.id === currentId)
      const next = all[(at + by + all.length) % all.length]
      if (next && next.id !== currentId) openConversation(next.id)
    },
    [conversations, currentId, openConversation],
  )

  useEffect(
    () =>
      commands?.register([
        {
          id: 'search',
          title: 'Search messages',
          run: search,
          enabled: () => ready,
        },
        { id: 'threads', title: 'Your threads', run: () => setSide({ is: 'threads' }), enabled: () => ready },
        { id: 'new-message', title: 'New message', run: () => openDialog('direct'), enabled: () => ready },
        { id: 'new-channel', title: 'New channel', run: () => openDialog('channel'), enabled: () => ready },
      ]),
    [commands, ready, search, setSide, openDialog],
  )
  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    // Menus and dialogs are drawn elsewhere and have keys of their own.
    if (!ready || e.defaultPrevented || !e.currentTarget.contains(e.target as Node)) return
    if (e.key === 'Escape' && side) {
      e.stopPropagation()
      closeSide()
    } else if (e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
      e.preventDefault()
      step(e.key === 'ArrowDown' ? 1 : -1)
    } else if (!tabId && (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'k') {
      // In a tab of the console this key opens its palette, which finds conversations, too.
      e.preventDefault()
      search()
    }
  }

  const screen = useMemo(
    (): Screen | null =>
      status && {
        host,
        model,
        status,
        me,
        people,
        conversations,
        narrow,
        openConversation,
        openThread,
        openPerson,
        openDirect,
        show: setSide,
        act,
      },
    [
      host,
      model,
      status,
      me,
      people,
      conversations,
      narrow,
      openConversation,
      openThread,
      openPerson,
      openDirect,
      setSide,
      act,
    ],
  )

  const made = (c: ConversationInfo) => {
    setDialog(null)
    openConversation(c.id)
  }
  const sidePanel = !side ? null : side.is === 'thread' ? (
    <Thread id={side.id} key={side.id} onClose={closeSide} visible={visible} />
  ) : side.is === 'threads' ? (
    <Threads onClose={closeSide} />
  ) : side.is === 'details' ? (
    current ? (
      <Details conversation={current} onClose={closeSide} />
    ) : null
  ) : side.is === 'team' ? (
    <Team onClose={closeSide} />
  ) : side.is === 'machines' ? (
    <Machines onClose={closeSide} />
  ) : (
    <PersonPanel key={side.name} name={side.name} onClose={closeSide} />
  )

  const showSide = sidePanel !== null
  const showList = !narrow || (listing && !showSide)
  const showTalk = narrow ? !listing && !showSide : !(medium && showSide)

  return (
    // A recording of the console never holds the chat.
    <PageShell className="tc-page ph-no-capture" onKeyDown={onKeyDown} ref={root}>
      <PageHeader
        actions={
          ready ? (
            <>
              <IconButton label="Team" onClick={() => setSide({ is: 'team' })} size="sm">
                <Users size={16} />
              </IconButton>
              <IconButton label="Your machines" onClick={() => setSide({ is: 'machines' })} size="sm">
                <Laptop size={16} />
              </IconButton>
            </>
          ) : null
        }
        description={status?.team?.host ? `${status.team.host}'s team` : undefined}
        icon={<MessagesSquare size={16} />}
        onClose={onRequestClose}
        title="Team chat"
      />
      {status && !connected ? (
        <div className="tc-offline" role="status">
          <WifiOff size={16} />
          <span>
            No connection to {status.machine || 'your machine'}.{' '}
            {ready ? 'What you write waits here and goes out by itself.' : ''}
          </span>
        </div>
      ) : ready && status && !status.online ? (
        <div className="tc-offline" role="status">
          <WifiOff size={16} />
          <span>Offline. You can read and write; messages go out when the team's server is back.</span>
        </div>
      ) : null}
      <div className="tc-body" data-narrow={narrow ? '' : undefined} ref={body}>
        {failure ? (
          <div className="tc-failure" role="alert">
            <CircleAlert size={16} />
            <span>{failure}</span>
            <IconButton label="Dismiss" onClick={() => setFailure(null)} size="xs">
              <X size={16} />
            </IconButton>
          </div>
        ) : null}
        {!status || !screen ? (
          problem ? (
            <div className="tc-fill">
              <StatusPanel
                action={
                  <Button onClick={() => void model.refresh()} size="sm" variant="secondary">
                    Try again
                  </Button>
                }
                detail={problem}
                headline="The chat worker does not answer"
                variant="alert"
              />
            </div>
          ) : null
        ) : ready ? (
          <ScreenContext.Provider value={screen}>
            {showList ? (
              <Sidebar
                onNewChannel={() => openDialog('channel')}
                onNewDirect={() => openDialog('direct')}
                selected={narrow ? null : (currentId ?? null)}
              />
            ) : null}
            {showTalk && current ? (
              <Conversation
                conversation={current}
                key={current.id}
                onBack={narrow ? () => setListing(true) : undefined}
                visible={visible}
              />
            ) : null}
            {sidePanel}
            {dialog === 'channel' ? <NewChannel onClose={closeDialog} onMade={made} /> : null}
            {dialog === 'direct' ? <NewDirect onClose={closeDialog} onMade={made} /> : null}
          </ScreenContext.Provider>
        ) : (
          <Setup model={model} recovery={recovery} status={status} />
        )}
      </div>
    </PageShell>
  )
}
