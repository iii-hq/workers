import {
  Button,
  type Host,
  IconButton,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  StatusPanel,
} from '@iii-dev/console-ui'
import { useContainerNarrow, usePaneState } from '@iii-dev/console-ui/hooks'
import { CircleAlert, Laptop, MessageSquare, WifiOff, X } from '@iii-workers/icons'
import { type KeyboardEvent, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { type Conversation as ConversationInfo, inside, lockedWords, onlyLooks } from './api'
import { canWriteIn } from './away'
import { Tile } from './bits'
import { Conversation } from './conversation'
import { forgetPictures } from './custom'
import { NewChannel, NewDirect } from './dialogs'
import { forgetDrafts } from './drafts'
import { PaneContext } from './head'
import { askLink } from './link-chip'
import { type LinkTo, linkTo, pageAlone } from './links'
import { listOptions } from './list-options'
import { listed, rowsOf } from './lists'
import { type ChatModel, useChat } from './model'
import { beside } from './panels'
import { say } from './say'
import { type Screen, ScreenContext, type Side, WIDE } from './screen'
import { forgetSearches, useFind } from './search'
import { JoinByLink, Setup } from './setup'
import { Sidebar } from './sidebar'
import { TakenOut, TakenOutOfOpen } from './taken-out'
import { askedToJoin, hostOf } from './team'
import { VIEWS } from './views'
import { usePlace } from './when'

/** Under this the page shows one thing at a time; under the next, a side takes the conversation's place. */
const ONE_COLUMN = 640
const TWO_COLUMNS = 1000

const NONE: readonly ConversationInfo[] = []
const MACHINES: Side = { is: 'machines' }

/** Where the hands are, a caret is welcome; on a phone it would open the keyboard. */
const typing = () => matchMedia('(pointer: fine)').matches

export function ChatPage({
  host,
  model,
  visible = true,
  tabId = '',
  paneId,
  panelSide = 'left',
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
  const [searching, setSearching] = useState(0)
  const find = useFind()
  const { change: look } = find
  const [dialog, setDialog] = useState<'channel' | 'direct' | null>(null)
  const [question, setQuestion] = useState<ReactNode>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const root = useRef<HTMLDivElement>(null)
  /** What had the focus before a panel or a dialog took it. */
  const before = useRef<HTMLElement | null>(null)

  useEffect(() => {
    model.onForget = () => {
      forgetDrafts()
      forgetSearches()
      forgetPictures()
    }
  }, [model])

  const clock = usePlace()
  useEffect(() => {
    model.clock = clock
  }, [model, clock.zone, clock.hour12])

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

  const both = !narrow && !medium
  const openConversation = useCallback(
    (id: string, message?: string, stay?: boolean) => {
      setFailure(null)
      setSelected(id)
      setListing(false)
      if (!stay || !both) setSideState(null)
      before.current = null
      void model.open(id, message)
    },
    [model, setSelected, both],
  )
  const openDirect = useCallback(
    async (name: string) => {
      const c = await model.call<ConversationInfo>('conversation::open-direct', { people: [name] })
      openConversation(c.id)
    },
    [model, openConversation],
  )
  const ask = useCallback(
    (next: ReactNode | null) => {
      if (next) remember()
      else comeBack()
      setQuestion(next)
    },
    [remember, comeBack],
  )
  const openThread = useCallback((id: string, message?: string) => setSide({ is: 'thread', id, message }), [setSide])
  const openLink = useCallback(
    (to: LinkTo) =>
      act(async () => {
        const { conversation, message, thread } = await askLink(model, to)
        openConversation(conversation, thread ?? message ?? undefined)
        if (thread) openThread(thread, message ?? undefined)
      }),
    [act, model, openConversation, openThread],
  )
  const openPerson = useCallback((name: string) => setSide({ is: 'person', name }), [setSide])

  // The team's link asks for a yes, once this machine's teams are known and nothing else waits for one.
  const [declined, setDeclined] = useState(0)
  const asked = panelContext && panelContext.id !== declined ? askedToJoin(panelContext.context) : null
  const waits = !status || recovery !== null || status.stage === 'starting' || status.stage === 'blocked'
  const joining = asked && !waits && status.team?.id !== hostOf(asked) ? asked : null

  // The conversation of before, else the one everyone is in.
  const outside = onlyLooks(status)
  const [lettingIn, setLettingIn] = useState(false)
  const letIn = useCallback(() => setLettingIn(true), [])
  // What was open beside the chat, and the ways in, are of where the machine stood before.
  const place = `${status?.team?.id} ${outside}`
  // biome-ignore lint/correctness/useExhaustiveDependencies: another place closes them
  useEffect(() => {
    setLettingIn(false)
    setSideState(null)
  }, [place])
  const ready = inside(status) && !(outside && lettingIn) && !recovery && !joining && known !== null
  // Somebody took the person out of what is on screen. They are not taken elsewhere: here is where they are told.
  const out = useChat(model, (s) => s.out.find((c) => c.id === selected))
  // An open channel can still be read.
  const lost = out && !conversations.some((c) => c.id === out.id) ? out : undefined
  useEffect(() => {
    if (lost) setSideState((now) => (now?.is === 'thread' ? null : now))
  }, [lost])
  const shown = useRef(selected)
  useEffect(() => {
    if (shown.current && shown.current !== selected) model.toldOut(shown.current)
    shown.current = selected
  }, [selected, model])
  const current = lost
    ? undefined
    : (conversations.find((c) => c.id === selected) ?? conversations.find((c) => c.main) ?? conversations[0])
  const currentId = current?.id
  useEffect(() => {
    if (ready && currentId && !model.state.talks[currentId]) void model.open(currentId)
  }, [ready, currentId, model])

  // A notice, a palette row or another page asks for a conversation.
  const applied = useRef(0)
  useEffect(() => {
    if (!ready || !panelContext || panelContext.id === applied.current) return
    applied.current = panelContext.id
    const wanted = panelContext.context as { machines?: boolean; view?: string } | null
    // It was asked for once: a page that is loaded again stays where the person went since.
    const opened = () => {
      const alone = pageAlone(location.hash)
      if (alone) history.replaceState(history.state, '', alone)
    }
    const view = VIEWS.find((v) => v.id === wanted?.view)?.side ?? (wanted?.machines && !outside ? MACHINES : null)
    if (view) {
      setSide(view)
      opened()
    }
    // Somebody may have written the link: only its ids are used, and here is where they lead, or that they do not.
    const to = linkTo(wanted)
    if (!to) return
    const { conversation } = to
    const known = conversations.some((c) => c.id === conversation)
    if (conversation && known && !to.message) {
      openConversation(conversation)
      if (to.thread) openThread(to.thread)
      opened()
      return
    }
    void openLink(to).then((found) => {
      if (found) opened()
      // What a notice was about can be deleted by now; the conversation is still the one that was asked for.
      if (found || !conversation || !known) return
      setSelected(conversation)
      setListing(false)
      void model.open(conversation)
      opened()
    })
  }, [ready, outside, panelContext, conversations, model, openConversation, openThread, openLink, setSelected, setSide])

  const search = useCallback(
    (filter?: string) => {
      look(filter ? { open: true, set: filter, typed: '' } : { open: true })
      setListing(true)
      setSearching((n) => n + 1)
      setSideState((now) => (narrow ? null : now))
      // A list that was put away takes the focus only once it is open again.
      const enter = (left: number) =>
        requestAnimationFrame(() => {
          const field = root.current?.querySelector<HTMLInputElement>('[data-chat-search]')
          field?.focus()
          // The next search begins with its own words, not after the last one's.
          field?.select()
          if (left > 0 && (!field || document.activeElement !== field)) enter(left - 1)
        })
      enter(20)
    },
    [narrow, look],
  )
  const step = useCallback(
    (by: 1 | -1) => {
      // As the list shows them now, in its order.
      const options = listOptions()
      const here = currentId ?? null
      const parts = listed(conversations, model.state.sections, options, here)
      const all = parts.flatMap((part) => rowsOf(part, options.folded, here))
      const at = all.findIndex((c) => c.id === currentId)
      const next = all[(at + by + all.length) % all.length]
      if (next && next.id !== currentId) openConversation(next.id)
    },
    [conversations, currentId, model, openConversation],
  )

  useEffect(
    () =>
      commands?.register([
        {
          id: 'search',
          title: 'Search messages',
          run: () => search(),
          enabled: () => ready,
        },
        ...VIEWS.map(({ id, command, side }) => ({
          id,
          title: command,
          run: () => setSide(side),
          enabled: () => ready,
        })),
        { id: 'new-message', title: 'New message', run: () => openDialog('direct'), enabled: () => ready && !outside },
        { id: 'new-channel', title: 'New channel', run: () => openDialog('channel'), enabled: () => ready && !outside },
      ]),
    [commands, ready, outside, search, setSide, openDialog],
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
        outside,
        letIn,
        openConversation,
        openThread,
        openLink,
        openPerson,
        openDirect,
        show: setSide,
        search,
        create: openDialog,
        ask,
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
      outside,
      letIn,
      openConversation,
      openThread,
      openLink,
      openPerson,
      openDirect,
      setSide,
      search,
      openDialog,
      ask,
      act,
    ],
  )

  const made = (c: ConversationInfo) => {
    setDialog(null)
    openConversation(c.id)
  }
  const sidePanel = side ? beside(side, { conversation: current, visible, onClose: closeSide }) : null

  const pane = useMemo(() => ({ onClose: onRequestClose }), [onRequestClose])
  const showSide = sidePanel !== null
  const showList = !narrow || (listing && !showSide)
  const wide = side !== null && WIDE.has(side.is) ? side.is : null
  const alone = medium || wide !== null
  const showTalk = narrow ? !listing && !showSide : !(alone && showSide)
  // Its field says it, where what is written waits.
  const saysAway = !!current && !outside && canWriteIn(current) && (showTalk || side?.is === 'thread')

  return (
    // A recording of the console never holds the chat.
    <PageShell className="tc-page ph-no-capture" onKeyDown={onKeyDown} ref={root}>
      {ready ? null : (
        <PageHeader className="tc-head tc-head--alone" onClose={onRequestClose}>
          <div className="tc-head__in">
            <Tile own>
              <MessageSquare size={18} />
            </Tile>
            <h1 className="tc-head__title">Team chat</h1>
          </div>
        </PageHeader>
      )}
      {saysAway ? null : status && !connected ? (
        <StatusPanel
          className="tc-offline"
          detail={ready && !outside ? 'What you write waits here and goes out by itself.' : undefined}
          headline={`No connection to ${status.machine || 'your machine'}`}
          icon={<WifiOff size={16} />}
          role="status"
          variant="warn"
        />
      ) : ready && status && !status.online ? (
        <StatusPanel
          className="tc-offline"
          detail={
            outside
              ? "You read what this machine has; it can be let in when the team's server is back."
              : "You can read and write; messages go out when the team's server is back."
          }
          headline="Offline"
          icon={<WifiOff size={16} />}
          role="status"
          variant="warn"
        />
      ) : ready && status && outside ? (
        <StatusPanel
          action={
            <Button onClick={letIn} size="sm" variant="secondary">
              Other ways
            </Button>
          }
          className="tc-offline"
          detail={
            <>
              Open Team chat on another machine of yours, see that it shows{' '}
              <strong className="tc-pairing">{status.pairing_code}</strong>, and let this one in.
              {status.locked ? ` ${lockedWords(status)} ${status.locked === 1 ? 'opens' : 'open'} then, too.` : ''}
            </>
          }
          headline="You can read here, not write yet"
          icon={<Laptop size={16} />}
          role="status"
          variant="warn"
        />
      ) : null}
      {ready && out && !lost ? (
        <TakenOutOfOpen conversation={out} model={model} onSeen={() => model.toldOut(out.id)} show={setSide} />
      ) : null}
      <div className="tc-body" data-narrow={narrow ? '' : undefined} ref={body}>
        {failure ? (
          <StatusPanel
            action={
              <IconButton label="Dismiss" onClick={() => setFailure(null)} size="xs">
                <X size={16} />
              </IconButton>
            }
            className="tc-failure"
            headline={failure}
            icon={<CircleAlert size={16} />}
            role="alert"
            variant="alert"
          />
        ) : null}
        {!status || !screen ? (
          problem ? (
            <PageMain className="tc-fill">
              <StatusPanel
                action={
                  <Button onClick={() => void model.refresh()} size="sm" variant="secondary">
                    Try again
                  </Button>
                }
                detail={problem}
                headline="The chat worker does not answer"
                icon={<CircleAlert size={16} />}
                variant="alert"
              />
            </PageMain>
          ) : null
        ) : joining ? (
          <PageMain>
            <JoinByLink
              address={joining}
              key={joining}
              model={model}
              onDecline={() => setDeclined(panelContext?.id ?? 0)}
              onSignIn={() => host.panels?.open({ pageId: 'iii-cloud' })}
              status={status}
            />
          </PageMain>
        ) : ready ? (
          <ScreenContext.Provider value={screen}>
            <PageBody side={panelSide}>
              {showList ? (
                <PaneContext.Provider value={narrow ? pane : null}>
                  <Sidebar
                    find={find}
                    onSearch={() => search()}
                    open={side?.is ?? null}
                    searching={searching}
                    selected={showTalk ? (currentId ?? null) : null}
                    side={panelSide}
                  />
                </PaneContext.Provider>
              ) : null}
              {showTalk && lost ? (
                <PageMain>
                  <PaneContext.Provider value={pane}>
                    <TakenOut conversation={lost} onBack={() => setListing(true)} />
                  </PaneContext.Provider>
                </PageMain>
              ) : null}
              {showTalk && current ? (
                <PageMain>
                  <PaneContext.Provider value={pane}>
                    <Conversation
                      beside={side?.is ?? null}
                      conversation={current}
                      key={current.id}
                      onBack={narrow ? () => setListing(true) : undefined}
                      visible={visible}
                    />
                  </PaneContext.Provider>
                </PageMain>
              ) : null}
              {!showSide ? null : showTalk ? (
                <PageSidebar aria-label="Beside the conversation" className="tc-beside">
                  {sidePanel}
                </PageSidebar>
              ) : (
                <PageMain>
                  <PaneContext.Provider value={pane}>{sidePanel}</PaneContext.Provider>
                </PageMain>
              )}
            </PageBody>
            {question}
            {dialog === 'channel' ? <NewChannel onClose={closeDialog} onMade={made} /> : null}
            {dialog === 'direct' ? <NewDirect onClose={closeDialog} onMade={made} /> : null}
          </ScreenContext.Provider>
        ) : (
          <PageMain>
            <Setup
              model={model}
              onBack={outside ? () => setLettingIn(false) : undefined}
              onSignIn={() => host.panels?.open({ pageId: 'iii-cloud' })}
              recovery={recovery}
              status={status}
              visible={visible}
            />
          </PageMain>
        )}
      </div>
    </PageShell>
  )
}
