import { Button, type Host, IconButton, PageHeader, type PageRenderProps, PageShell, StatusPanel } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useContainerNarrow, usePaneState } from '@iii-dev/console-ui/hooks'
import { Laptop, MessagesSquare, Users, WifiOff, X } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { Conversation as ConversationInfo } from './api'
import { Conversation, Thread } from './conversation'
import { NewChannel, NewDirect } from './dialogs'
import { type ChatModel, useChat } from './model'
import { Details, Machines, PersonPanel, Team } from './panels'
import { type Screen, ScreenContext, type Side } from './screen'
import { Setup } from './setup'
import { Sidebar } from './sidebar'

/** Under this the page shows one thing at a time; under the next, a side takes the conversation's place. */
const ONE_COLUMN = 640
const TWO_COLUMNS = 1000

const NONE: readonly ConversationInfo[] = []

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

  const [selected, setSelected] = usePaneState<string | null>(`chat-client:conversation:${paneId || tabId || 'page'}`, null)
  const [side, setSide] = useState<Side | null>(null)
  /** On a narrow screen, whether the list is in front. */
  const [listing, setListing] = useState(true)
  const [dialog, setDialog] = useState<'channel' | 'direct' | null>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const root = useRef<HTMLDivElement>(null)

  const act = useCallback(async (what: () => Promise<unknown>) => {
    setFailure(null)
    try {
      await what()
      return true
    } catch (error) {
      setFailure(errorMessage(error))
      return false
    }
  }, [])

  const openConversation = useCallback(
    (id: string, message?: string) => {
      setFailure(null)
      setSelected(id)
      setListing(false)
      setSide(null)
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
  const openThread = useCallback((id: string) => setSide({ is: 'thread', id }), [])
  const openPerson = useCallback((name: string) => setSide({ is: 'person', name }), [])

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
    const wanted = panelContext.context as { conversation?: string; message?: string; thread?: string | null } | null
    if (typeof wanted?.conversation !== 'string') return
    openConversation(wanted.conversation, wanted.thread ?? wanted.message)
    if (wanted.thread) openThread(wanted.thread)
  }, [ready, panelContext, openConversation, openThread])

  useEffect(
    () =>
      commands?.register([
        {
          id: 'search',
          title: 'Search messages',
          run: () => {
            setListing(true)
            requestAnimationFrame(() => root.current?.querySelector<HTMLElement>('[data-chat-search]')?.focus())
          },
          enabled: () => ready,
        },
        { id: 'new-message', title: 'New message', run: () => setDialog('direct'), enabled: () => ready },
        { id: 'new-channel', title: 'New channel', run: () => setDialog('channel'), enabled: () => ready },
      ]),
    [commands, ready],
  )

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
    [host, model, status, me, people, conversations, narrow, openConversation, openThread, openPerson, openDirect, act],
  )

  const made = (c: ConversationInfo) => openConversation(c.id)
  const closeSide = () => setSide(null)
  const sidePanel = !side ? null : side.is === 'thread' ? (
    <Thread id={side.id} key={side.id} onClose={closeSide} visible={visible} />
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
    <PageShell className="tc-page ph-no-capture" ref={root}>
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
      {ready && status && !status.online ? (
        <div className="tc-offline" role="status">
          <WifiOff size={16} />
          <span>Offline. You can read and write; messages go out when the team's server is back.</span>
        </div>
      ) : null}
      {failure ? (
        <div className="tc-failure" role="alert">
          <span>{failure}</span>
          <IconButton label="Dismiss" onClick={() => setFailure(null)} size="xs">
            <X size={16} />
          </IconButton>
        </div>
      ) : null}
      <div className="tc-body" data-narrow={narrow ? '' : undefined} ref={body}>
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
                onNewChannel={() => setDialog('channel')}
                onNewDirect={() => setDialog('direct')}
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
            {dialog === 'channel' ? <NewChannel onClose={() => setDialog(null)} onMade={made} /> : null}
            {dialog === 'direct' ? <NewDirect onClose={() => setDialog(null)} onMade={made} /> : null}
          </ScreenContext.Provider>
        ) : (
          <Setup model={model} recovery={recovery} status={status} />
        )}
      </div>
    </PageShell>
  )
}
