import { PanelLeft, PanelRight, SquarePen } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  NewChatDialog,
  type NewChatDraft,
} from '@/components/chat/NewChatDialog'
import {
  AskProject,
  type AskProjectHandle,
  type NewChatStart,
} from '@/components/projects/AskProject'
import { ProjectDialogHost } from '@/components/projects/ProjectDialogHost'
import { requestProjectDialog } from '@/components/projects/project-dialog-request'
import { ConversationSidebar } from '@/components/sidebar/ConversationSidebar'
import { Button } from '@/components/ui/Button'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { IconButton } from '@/components/ui/IconButton'
import { PageHeader, PageSidebar } from '@/components/ui/PageChrome'
import { StatusPanel } from '@/components/ui/StatusPanel'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useContainerNarrow } from '@/hooks/use-container-narrow'
import { blankDraft } from '@/hooks/use-conversations'
import { useDefaultWorkingDir } from '@/hooks/use-default-working-dir'
import { hasDesktopPointer, useMediaQuery } from '@/hooks/use-media-query'
import { useConversationsWithNeeds, useNeedsYou } from '@/hooks/use-needs-you'
import {
  useConversationsWithWaiting,
  useObserverWaiting,
} from '@/hooks/use-observer-waiting'
import { recentFolderPaths } from '@/lib/backend/folders'
import { NO_PROJECT } from '@/lib/backend/projects'
import { closeSideChat } from '@/lib/backend/side-chats'
import {
  endSideChat,
  isSideChat,
  markDisplayed,
  SIDE_CHAT_QUESTION_KEY,
  shownInAnyTab,
  sideChatOf,
  sideChatsLeftByClosedTabs,
  sideChatsMadeHere,
} from '@/lib/chat-aside'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { useChatDraftSeed } from '@/lib/chat-draft-seeds'
import {
  claimChatPaneLead,
  isChatPaneLead,
  loadPaneChat,
  mountChatPane,
  pendingShownChat,
  savePaneChat,
  useIsChatPaneLead,
} from '@/lib/chat-pane-selection'
import {
  type ChatDialog,
  onChatDialogRequest,
  onChatShownRequest,
  onProjectChatRequest,
  type ProjectChatRequest,
} from '@/lib/chat-requests'
import {
  attachToChat,
  claimDraftSend,
  requestComposerFocus,
  sendDraftWhenReady,
} from '@/lib/composer-insert'
import { useConversationsCtx } from '@/lib/conversations-context'
import { errText } from '@/lib/errors'
import { useFinishedUnseen } from '@/lib/finished-unseen'
import { NEUTRAL_SURFACE } from '@/lib/neutral-surface'
import {
  draftFromStart,
  NOTHING_PASTED,
  unsentChat,
} from '@/lib/new-chat-draft'
import { useNewChatMode } from '@/lib/new-chat-mode'
import { placeBeside } from '@/lib/new-chat-places'
import { hasUsedChats } from '@/lib/new-chat-rows'
import { isAskingForProject } from '@/lib/palette/new-chat-page'
import { requestPaletteOpen } from '@/lib/palette/open-request'
import { useSeenFailures } from '@/lib/seen-failures'
import {
  getRemovalPreview,
  type RemovalPreview,
} from '@/lib/sessions/removal-preview'
import { useChatsOnScreen } from '@/lib/shown-chats'
import { draftLike, noticeInterruptedSends } from '@/lib/start-in-background'
import { saveNewChatNoProject } from '@/lib/storage'
import { offerUndo } from '@/lib/undo-offers'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'
import type { PageCommandsApi, PanelSide } from '@/types/injectable-ui'
import { BackgroundNotices } from './BackgroundNotices'
import { ChatView } from './ChatView'
import { ClaudeAccountsDialogHost } from './ClaudeAccountsDialog'
import { ConversationLoadNotice } from './ConversationLoadNotice'
import { ConversationSkeleton } from './ConversationSkeleton'
import { ImportConversationsDialog } from './ImportConversationsDialog'
import {
  TerminalSessionsButton,
  TerminalSessionsNotice,
} from './TerminalSessionsNotice'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

export type ChatPanelDensity = 'route' | 'dock'

interface ChatPanelProps {
  density?: ChatPanelDensity
  /** Session pinned to this workspace pane; leaves the global chat untouched. */
  conversationId?: string
  /**
   * The hosting workspace pane (`chatPaneKey(tab, pane)`): an unpinned pane
   * keeps its own chat under it instead of mirroring the one picked last
   * anywhere (`lib/chat-pane-selection`). Absent, the panel shows the
   * active chat.
   */
  paneKey?: string
  /** Outer edge occupied by this pane in a split workspace. */
  panelSide?: PanelSide
  /** Close the hosting pane — the header's standard ✕ when present. */
  onRequestClose?: () => void
  /** The pane can be seen: not behind another tab. */
  visible?: boolean
  /** The pane's command registrar; chat's keys and palette rows go through it. */
  commands?: PageCommandsApi
}

/**
 * Container width (px) below which the panel collapses to the drill-in
 * session-list ⇄ chat flow (same pattern as the directory worker's page).
 * Keeps split workspace columns useful while still collapsing genuinely
 * narrow containers. Phone viewports are handled separately so this logic
 * stays aligned with Tailwind's `sm` breakpoint.
 */
const NARROW_BELOW = 560
/**
 * A side chat untouched this long ends (see the effect below)… On an engine
 * with side chats that only ever ends an empty one: `close` keeps a side
 * chat with messages (chat-projects §2.4).
 */
const SIDE_CHAT_IDLE_MS = 2 * 60 * 60 * 1000
/** …checked this often while the ADE stays open. */
const SIDE_CHAT_SWEEP_MS = 5 * 60 * 1000
const MOBILE_VIEWPORT_QUERY = '(max-width: 639px)'

const FIELDS =
  'input, textarea, select, iframe, [contenteditable="true"], [role="textbox"]'

/** Whether somebody writes somewhere on the page, but not in this pane. */
function writesOutside(pane: HTMLElement | null): boolean {
  const at = document.activeElement
  return at?.matches(FIELDS) === true && !pane?.contains(at)
}

/**
 * The chat surface: conversation sidebar + active chat.
 *
 * Layout adapts both to the panel width (the console can host it in panes)
 * and to the phone breakpoint used by the surrounding UI. In narrow mode,
 * the session list is its own full-width page; opening a conversation swaps
 * it for the chat with a ← back button. The view defaults to the chat so
 * squeezing a pane mid-conversation never yanks the operator to the list.
 */
export function ChatPanel({
  density = 'route',
  conversationId,
  paneKey,
  panelSide = 'left',
  onRequestClose,
  visible = true,
  commands,
}: ChatPanelProps) {
  const {
    conversations,
    conversationRecords,
    activeId,
    active,
    watchConversation,
    createNew,
    discardDraft,
    select,
    rename,
    saveDetails,
    moveToProject,
    remove,
    setModel,
    setThinkingLevel,
    setSpeed,
    setWorkingDir,
    chooseNoProject,
    setSystemPrompt,
    setAgentProfile,
    getDraftText,
    setDraftText,
    getDraftAttachments,
    setDraftAttachments,
    appendMessage,
    updateMessage,
    compactConversation,
    backend,
    modelOptions,
    catalogLoading,
    connectionState,
    conversationsLoading,
    conversationsError,
    conversationLoadErrors,
    retryConversations,
    conversationsHasMore,
    loadMoreConversations,
    singleConversations,
    missingConversationIds,
    restoreDraft,
    addDraft,
    shellAvailable,
    shellLoading,
  } = useConversationsCtx()
  const drafts = {
    getDraftText,
    setDraftText,
    getDraftAttachments,
    setDraftAttachments,
  }
  const [importOpen, setImportOpen] = useState(false)
  const pinned = conversationId !== undefined
  // Chat projects (chat-projects §1.3): only on an engine that has them.
  const realBackend = backend.id === 'real'
  const chatProjects = useChatProjects(realBackend)
  // The launch folder: under No project, a chat there shows no folder line.
  const defaultFolder = useDefaultWorkingDir(
    chatProjects.available && chatProjects.loaded,
  )
  const chatCaps = useChatCapabilities(realBackend)
  // An unpinned workspace pane keeps its own chat: picking another chat in
  // another tab or pane leaves this one where it was. Its first chat is one
  // an outside request opened it for, else the one it showed last, else the
  // active chat.
  const ownKey = pinned ? undefined : paneKey
  const [ownId, setOwnId] = useState<string | null>(() =>
    ownKey === undefined
      ? null
      : (pendingShownChat() ?? loadPaneChat(ownKey) ?? activeId),
  )
  const ownConversation =
    ownKey !== undefined && ownId
      ? conversations.find((conversation) => conversation.id === ownId)
      : undefined
  // A pane that opens before its chat is listed waits for it and shows the
  // active one meanwhile. After a reload that is an empty draft, all the list
  // holds until the engine answers. It keeps showing that one until the effect
  // below has decided: for one render the other chat would take the caret from
  // somebody who has begun to write.
  const [waiting, setWaiting] = useState(
    () => ownKey !== undefined && ownId !== null && !ownConversation,
  )
  // A pinned column keeps showing its chat when another client archives it:
  // the sidebar drops the conversation, the record stays (chat-archive §7).
  const displayedConversation = pinned
    ? ((conversationRecords ?? conversations).find(
        (conversation) => conversation.id === conversationId,
      ) ?? null)
    : waiting
      ? active
      : (ownConversation ?? active)
  const displayedId = pinned
    ? conversationId
    : (displayedConversation?.id ?? activeId)
  // A chat that opens takes the caret in the pane the person is in, unless it
  // comes back by itself while they write elsewhere. Decided once per chat: a
  // press on the pane later must not pull the caret into the composer.
  const leadsNow = useIsChatPaneLead(ownKey)
  const [quietId, setQuietId] = useState<string | null>(null)
  const [opened, setOpened] = useState({ id: displayedId, caret: true })
  if (opened.id !== displayedId) {
    setOpened({ id: displayedId, caret: leadsNow && displayedId !== quietId })
    setQuietId(null)
  }

  useEffect(() => {
    if (!displayedId) return
    return watchConversation(displayedId)
  }, [displayedId, watchConversation])
  // A pinned column showing an unsent draft (a worker page's side chat) that this browser doesn't have — it was
  // opened in another browser, or before a reload — is brought back from the seed the layout keeps for it.
  const pinnedMissing =
    pinned &&
    conversationId !== undefined &&
    !displayedConversation &&
    missingConversationIds.has(conversationId)
  const draftSeed = useChatDraftSeed(pinnedMissing ? conversationId : undefined)
  useEffect(() => {
    if (pinnedMissing && conversationId !== undefined && draftSeed)
      restoreDraft(conversationId, draftSeed)
  }, [pinnedMissing, conversationId, draftSeed, restoreDraft])
  // The pane's own chat is held for as long as it is this one. That finds a
  // remembered chat outside the loaded list, the way a pinned pane's watch
  // does. And it is never let go between waiting for it and showing it, or
  // the store would read it a second time.
  const heldId = ownKey === undefined ? null : ownId
  useEffect(() => {
    if (!heldId) return
    return watchConversation(heldId)
  }, [heldId, watchConversation])

  // A remembered chat that no longer exists (an unsent draft from before a
  // reload, a deleted chat, another stack's chat) is let go: the pane falls
  // back to the active chat instead of holding an id nothing will show.
  const ownGone =
    ownKey !== undefined &&
    ownId !== null &&
    !ownConversation &&
    missingConversationIds.has(ownId)
  useEffect(() => {
    if (ownGone) setOwnId(null)
  }, [ownGone])

  useEffect(() => {
    if (ownKey !== undefined && ownId) savePaneChat(ownKey, ownId)
  }, [ownKey, ownId])
  // The lead pane (the one used last) follows the active chat; on mount, a
  // pane that takes the lead (a workspace tab switched to) hands its own
  // chat back to the store instead, so the active chat is the one in front
  // of the person.
  const conversationsRef = useRef(conversations)
  conversationsRef.current = conversations
  const ownIdRef = useRef(ownId)
  ownIdRef.current = ownId
  const handedBackRef = useRef(false)
  /** The chat that just came back by itself: nobody asked to see it. */
  const broughtBackRef = useRef<string | null>(null)
  /** The active chat a waiting pane last had no part in. */
  const givenIdRef = useRef<string | null>(null)
  const surfaceRef = useRef<HTMLDivElement | null>(null)
  useEffect(() => (ownKey ? mountChatPane(ownKey) : undefined), [ownKey])
  useEffect(() => {
    if (ownKey === undefined) return
    const leads = isChatPaneLead(ownKey)
    const own = ownIdRef.current
    const known = conversations.some((c) => c.id === own)
    if (waiting) {
      // The first chat the store settles on is nobody's choice, and what
      // becomes active while another pane leads is that pane's doing.
      const settled = conversations.some((c) => c.id === activeId)
      if (givenIdRef.current === null ? settled : !leads)
        givenIdRef.current = activeId
      const picked =
        givenIdRef.current !== null &&
        activeId !== own &&
        activeId !== givenIdRef.current
      if (own && !picked && !known && !missingConversationIds.has(own)) return
      if (picked) handedBackRef.current = true
      else if (known && own !== activeId) {
        // Also in a pane that doesn't lead: a phone stays on its list.
        broughtBackRef.current = own
        if (writesOutside(surfaceRef.current)) setQuietId(own)
      }
      setWaiting(false)
    }
    if (!leads) return
    if (!handedBackRef.current) {
      handedBackRef.current = true
      // Only a chat the store knows is handed back: `select` holds an
      // unknown id until it loads, and one that never will (gone since)
      // would leave the pane on "No chat selected".
      if (own && own !== activeId && known) {
        broughtBackRef.current = own
        select(own)
        return
      }
    }
    if (activeId && activeId !== own) setOwnId(activeId)
  }, [ownKey, activeId, select, conversations, missingConversationIds, waiting])
  // Pressing or focusing the pane makes it the lead and its chat active.
  const claimLead = useCallback(() => {
    if (ownKey === undefined || isChatPaneLead(ownKey)) return
    claimChatPaneLead(ownKey)
    // A press alone is no choice: a pane that waits goes on waiting. What is
    // active by then is the other pane's doing, also when the effect above has
    // not seen it yet.
    if (waiting) {
      if (givenIdRef.current !== null) givenIdRef.current = activeId
      return
    }
    handedBackRef.current = true
    const own = ownIdRef.current
    if (own && conversationsRef.current.some((c) => c.id === own)) select(own)
  }, [ownKey, select, waiting, activeId])
  /** Show `id` in this pane (and make it the active chat). */
  const showInPane = useCallback(
    (id: string) => {
      if (ownKey !== undefined) {
        claimChatPaneLead(ownKey)
        handedBackRef.current = true
        setWaiting(false)
        setOwnId(id)
        setOpened({ id, caret: true })
      }
    },
    [ownKey],
  )
  // Somebody uses the chat a waiting pane shows meanwhile: they stay in it.
  // A file can arrive once the pane shows another chat: the composer it was
  // pasted in is gone then, and the pane stays where it is.
  const waitingRef = useRef(waiting)
  waitingRef.current = waiting
  const displayedIdRef = useRef(displayedId)
  displayedIdRef.current = displayedId
  const keepStandIn = useCallback(() => {
    if (!waitingRef.current || displayedIdRef.current !== displayedId) return
    if (displayedId) showInPane(displayedId)
  }, [displayedId, showInPane])

  // With the engine's side chats, every ending below goes through
  // `harness::side-chat::close`, which deletes a side chat only when nothing
  // was sent in it; one with messages stays until it is deleted or kept.
  const engineSideChats = chatCaps.sideChats
  const endWith = useCallback(
    (id: string): Promise<void> =>
      engineSideChats ? closeSideChat(id).then(() => undefined) : remove(id),
    [engineSideChats, remove],
  )
  // Side chats end, besides Discard: two hours untouched, with their main
  // chat (deleted here, in another tab or elsewhere: the list marks it
  // missing), and when every ADE tab of this browser is closed. Leaving a
  // conversation keeps them. One whose conversation a panel of this tab
  // shows is never idle.
  useEffect(
    () => (displayedId ? markDisplayed(displayedId) : undefined),
    [displayedId],
  )
  // The server's list, not the local draft the list boots with — and, on a
  // real engine, its catalogue: whether an ending deletes or asks `close`.
  const listed =
    !conversationsLoading &&
    !conversationsError &&
    (!realBackend || chatCaps.loaded)
  useEffect(() => {
    if (!listed) return
    // Never one still working, nor one any tab of the browser shows.
    const sweep = async () => {
      const cutoff = Date.now() - SIDE_CHAT_IDLE_MS
      const idle = conversationsRef.current.filter(
        (conversation) =>
          sideChatOf(conversation) !== null &&
          !(SIDE_CHAT_QUESTION_KEY in (conversation.sessionMetadata ?? {})) &&
          conversation.updatedAt < cutoff &&
          conversation.status !== 'working',
      )
      if (idle.length === 0) return
      const shown = await shownInAnyTab()
      for (const conversation of idle) {
        const main = sideChatOf(conversation)
        if (main !== null && !shown.has(main) && !shown.has(conversation.id)) {
          endSideChat(conversation.id, endWith)
        }
      }
    }
    // A microtask: a pane mounted in the same commit has marked what it
    // shows by then.
    queueMicrotask(() => void sweep())
    const timer = window.setInterval(() => void sweep(), SIDE_CHAT_SWEEP_MS)
    return () => window.clearInterval(timer)
  }, [listed, endWith])
  const [leftByClosedTabs, setLeftByClosedTabs] = useState<readonly string[]>(
    [],
  )
  useEffect(() => {
    void sideChatsLeftByClosedTabs().then(setLeftByClosedTabs)
  }, [])
  useEffect(() => {
    if (!listed) return
    for (const id of leftByClosedTabs) {
      const conversation = conversations.find((c) => c.id === id)
      if (!conversation) continue
      if (
        isSideChat(conversation) &&
        !(SIDE_CHAT_QUESTION_KEY in (conversation.sessionMetadata ?? {}))
      )
        endSideChat(id, endWith)
      // Kept in another browser: not a side chat any more.
      else sideChatsMadeHere.delete(id)
    }
  }, [listed, leftByClosedTabs, conversations, endWith])
  useEffect(() => {
    // The engine deletes a conversation's side chats with its tree.
    if (!listed || engineSideChats || !missingConversationIds?.size) return
    for (const conversation of conversations) {
      const main = sideChatOf(conversation)
      if (
        main !== null &&
        missingConversationIds.has(main) &&
        !(SIDE_CHAT_QUESTION_KEY in (conversation.sessionMetadata ?? {}))
      ) {
        endSideChat(conversation.id, remove)
      }
    }
  }, [listed, conversations, missingConversationIds, remove, engineSideChats])

  const [rootRef, containerNarrow] = useContainerNarrow(NARROW_BELOW)
  const mobileViewport = useMediaQuery(MOBILE_VIEWPORT_QUERY)
  const narrow = containerNarrow || mobileViewport
  // Which page the narrow flow shows. Only consulted while narrow; kept
  // across resizes so widening and re-squeezing lands where you left off.
  const [narrowView, setNarrowView] = useState<'list' | 'chat'>('chat')
  // Snapshot the identity: server deletion events can remove the sidebar row
  // before the tree operation is terminal, without dismissing this dialog.
  const [pendingRemoval, setPendingRemoval] = useState<RemovalPreview | null>(
    null,
  )
  const [checkingRemoval, setCheckingRemoval] = useState(false)
  const [previewError, setPreviewError] = useState<{
    id: string
    message: string
  } | null>(null)
  const previewWaitRef = useRef<symbol | null>(null)
  const [removalPending, setRemovalPending] = useState(false)
  const [removalError, setRemovalError] = useState<string | null>(null)
  const removalWaitRef = useRef<AbortController | null>(null)

  useEffect(
    () => () => {
      // Unmount only ends the browser subscription; it never stops a backend turn.
      previewWaitRef.current = null
      removalWaitRef.current?.abort()
      removalWaitRef.current = null
    },
    [],
  )

  // Header-level actions can create/select a conversation outside this
  // component. On phones, follow that new active id into the chat page.
  const stayOnListRef = useRef(false)
  useEffect(() => {
    const byItself = broughtBackRef.current === displayedId
    broughtBackRef.current = null
    const stay = stayOnListRef.current || byItself
    stayOnListRef.current = false
    if (mobileViewport && displayedId && !stay) setNarrowView('chat')
  }, [displayedId, mobileViewport])

  const handleDiscardDraft = useCallback(
    (id: string, keyboard: boolean) => {
      const discarded = discardDraft(id)
      if (!discarded) return
      const { replacement } = discarded
      // A blank chat takes the open one's place, and gives it back on undo: a
      // phone stays on the list through both.
      stayOnListRef.current = replacement !== null
      // Nor is it a choice in a pane that waits for its own chat.
      if (replacement !== null && waitingRef.current)
        givenIdRef.current = replacement
      offerUndo({
        kind: 'discard-draft',
        summary: (count) =>
          count === 1 ? 'Draft discarded' : `${count} drafts discarded`,
        undo: () => {
          const isBack =
            replacement !== null && displayedIdRef.current === replacement
          stayOnListRef.current = isBack
          discarded.undo()
          // After it: until then the blank chat is the active one.
          if (isBack && waitingRef.current) givenIdRef.current = id
        },
        commit: discarded.commit,
        focus: keyboard,
      })
    },
    [discardDraft],
  )

  // An outside request to show a chat (a setup wizard example, a page that
  // started a turn, a @session pill) also moves a narrow desktop pane off its
  // list. A new active id alone does not: deleting the open chat from the list
  // keeps the list, and so does a resize.
  useEffect(
    () =>
      pinned
        ? undefined
        : onChatShownRequest((id) => {
            setNarrowView('chat')
            // Asked for the chat that stands in: that is a choice too.
            if (waiting && leadsNow && id === displayedId) keepStandIn()
          }),
    [pinned, waiting, leadsNow, displayedId, keepStandIn],
  )

  const handleSelect = useCallback(
    (id: string) => {
      // The list calls it a draft, so opening it must not send it.
      if (id !== displayedId) claimDraftSend(id)
      showInPane(id)
      select(id)
      setNarrowView('chat')
    },
    [select, showInPane, displayedId],
  )

  // New chat opens what the person chose in Settings: a blank chat (the
  // welcome screen and its composer) or the quick dialog (project, first
  // message, model), where the chat is born with its first message on the
  // way rather than as an empty draft.
  const newChatMode = useNewChatMode()
  const [newChatOpen, setNewChatOpen] = useState(false)
  const [newChatStart, setNewChatStart] = useState<NewChatStart | null>(null)
  const askProjectRef = useRef<AskProjectHandle>(null)
  const openNewChatDialog = useCallback((start: NewChatStart | null) => {
    setNewChatStart(start)
    setNewChatOpen(true)
  }, [])
  // The chat New chat was pressed in, for as long as its question is up.
  const askedFrom = useRef<Conversation | null>(null)
  const openNewChat = useCallback(() => {
    if (!isAskingForProject()) askedFrom.current = displayedConversation
    if (newChatMode === 'dialog') {
      // Already open: somebody may be writing in it.
      if (newChatOpen) return
      if (!askProjectRef.current?.askForDialog()) openNewChatDialog(null)
      return
    }
    const id = createNew()
    showInPane(id)
    setNarrowView('chat')
    askProjectRef.current?.ask(id)
  }, [
    newChatMode,
    newChatOpen,
    createNew,
    showInPane,
    openNewChatDialog,
    displayedConversation,
  ])
  // Start in background: the same choices in an empty chat, ready to write in.
  // Send and go on: the next chat of the list, which has the unsent ones too.
  const openNextChat = useCallback(
    (from: Conversation, nextId?: string | null) => {
      if (nextId && conversations.some(({ id }) => id === nextId)) {
        handleSelect(nextId)
        if (hasDesktopPointer()) requestComposerFocus()
        return
      }
      const next = draftLike(from)
      addDraft(next)
      handleSelect(next.id)
      // Not on a phone: its keyboard would come up over the notice.
      if (hasDesktopPointer()) requestComposerFocus()
    },
    [addDraft, handleSelect, conversations],
  )
  // biome-ignore lint/correctness/useExhaustiveDependencies: once, on boot.
  useEffect(() => {
    if (!pinned) void noticeInterruptedSends(backend.hasMessage)
  }, [])

  // In the project of the chat this pane shows; without one, New chat asks.
  const placeOf = (chat: Conversation | null) =>
    placeBeside(
      chat,
      chatProjects.projects,
      recentFolderPaths(),
      chatProjects.available,
    )
  const beside = placeOf(displayedConversation)
  const openNewChatBeside = (at = beside) => {
    if (!at) openNewChat()
    else if (newChatMode === 'page') handleProjectAdded(at.folder, true)
    else if (!newChatOpen)
      openNewChatDialog({
        ...NOTHING_PASTED,
        workingDir: at.folder,
        noProject: false,
      })
  }
  const openNewChatWithoutProject = () => {
    if (newChatMode === 'dialog') {
      if (!newChatOpen)
        openNewChatDialog({
          ...NOTHING_PASTED,
          workingDir: null,
          noProject: true,
        })
      return
    }
    // A blank chat is the new one already; a written one stays as it is.
    const unsent = blankDraft(conversations, activeId, (chat) =>
      Boolean(
        getDraftText(chat.id)?.trim() || getDraftAttachments(chat.id)?.length,
      ),
    )
    // One left before its send got to go doesn't go by itself later.
    if (!unsent && activeId) claimDraftSend(activeId)
    const id = createNew(unsent ? undefined : { text: '', noProject: true })
    showInPane(id)
    if (unsent) {
      if (unsent.projectId !== undefined && unsent.projectId !== NO_PROJECT)
        void moveToProject(id, NO_PROJECT).catch(() => undefined)
      chooseNoProject(id)
    }
    saveNewChatNoProject(true)
    setNarrowView('chat')
  }
  const startNewChat: Record<ChatDialog, () => void> = {
    'new-chat': openNewChat,
    'new-chat-here': () => openNewChatBeside(),
    'new-chat-where-asked': () => openNewChatBeside(placeOf(askedFrom.current)),
    'new-chat-without-project': openNewChatWithoutProject,
  }
  const startNewChatRef = useRef(startNewChat)
  startNewChatRef.current = startNewChat

  // The sidebar's verbs, beside the chat's own: both live in the same pane.
  useEffect(() => {
    if (pinned) return
    return commands?.register([
      {
        id: 'new-chat',
        title: 'New chat',
        detail: 'Start a chat',
        keywords: ['conversation', 'session', 'create'],
        run: () => startNewChatRef.current['new-chat'](),
      },
    ])
  }, [commands, pinned])

  // `send: false` is the dialog's "open as a full chat": the same choices,
  // left in a blank chat's composer for the person to finish.
  const handleNewChat = useCallback(
    (draft: NewChatDraft, { send = true }: { send?: boolean } = {}) => {
      const noProject = !draft.workingDir && draft.noProject === true
      const id = createNew({ text: draft.text, title: draft.title, noProject })
      showInPane(id)
      setSystemPrompt(id, draft.systemPrompt)
      // The profile first: it sets its own model and effort, and the
      // dialog's pickers (which may have overridden them) apply after.
      if (draft.agentProfile) setAgentProfile(id, draft.agentProfile)
      if (draft.model) setModel(id, draft.model)
      setThinkingLevel(id, draft.thinkingLevel)
      // The dialog's folder choice is the default for the next new chat.
      if (draft.workingDir) {
        // A folder it only goes on in is not the next new chat's default.
        const keep = draft.keepFolder === true
        setWorkingDir(id, draft.workingDir, { keep, remember: !keep })
        if (draft.projectId) void moveToProject(id, draft.projectId)
        saveNewChatNoProject(false)
      } else if (noProject) {
        saveNewChatNoProject(true)
      }
      // The chips ride in the chat's draft, so the composer opens holding
      // them and a decided send carries them with the text.
      if (draft.attachments.length > 0) {
        setDraftAttachments(id, draft.attachments)
      }
      if (send) sendDraftWhenReady(id, draft.text)
      setNarrowView('chat')
    },
    [
      createNew,
      showInPane,
      setSystemPrompt,
      setAgentProfile,
      setModel,
      setThinkingLevel,
      setWorkingDir,
      moveToProject,
      setDraftAttachments,
    ],
  )

  const openChatUnsent = useCallback(
    (draft: NewChatDraft) => handleNewChat(draft, { send: false }),
    [handleNewChat],
  )
  const startAnotherChat = useCallback(
    async (start: NewChatStart) =>
      handleNewChat(await draftFromStart(start), { send: false }),
    [handleNewChat],
  )

  // A new chat scoped to a project's folder, so the first message lands
  // where the user pointed.
  const handleProjectAdded = useCallback(
    (path: string, orNext?: boolean) => {
      const id = createNew()
      showInPane(id)
      setWorkingDir(id, path)
      askProjectRef.current?.check(id, path, orNext)
      saveNewChatNoProject(false)
      setNarrowView('chat')
    },
    [createNew, setWorkingDir, showInPane],
  )

  // The shortcuts reach the pane through the request bus (App dispatches
  // them); a pinned pane leaves the global chat's dialogs alone, and of two
  // unpinned ones only the lead (the one used last) answers.
  useEffect(
    () =>
      pinned
        ? undefined
        : onChatDialogRequest((dialog) => {
            if (ownKey !== undefined && !isChatPaneLead(ownKey)) return
            startNewChatRef.current[dialog]()
          }),
    [pinned, ownKey],
  )

  // A project was added: the chat it was picked for goes there with all that
  // is written in it, else a new one starts there. Handled a render later,
  // when the panel knows the project too.
  const [projectChat, setProjectChat] = useState<ProjectChatRequest | null>(
    null,
  )
  useEffect(
    () =>
      pinned
        ? undefined
        : onProjectChatRequest((request) => {
            if (ownKey === undefined || isChatPaneLead(ownKey))
              setProjectChat(request)
          }),
    [pinned, ownKey],
  )
  useEffect(() => {
    if (!projectChat) return
    setProjectChat(null)
    const { folder, chatId } = projectChat
    const chat =
      chatId === undefined ? undefined : unsentChat(conversations, chatId)
    if (!chat) {
      handleProjectAdded(folder)
      return
    }
    showInPane(chat.id)
    setWorkingDir(chat.id, folder)
    askProjectRef.current?.check(chat.id, folder)
    saveNewChatNoProject(false)
    setNarrowView('chat')
  }, [
    projectChat,
    conversations,
    handleProjectAdded,
    showInPane,
    setWorkingDir,
  ])

  const handleBack = useCallback(() => {
    setNarrowView('list')
  }, [])

  const performRemoval = useCallback(
    async (target: RemovalPreview, silent = false) => {
      if (removalWaitRef.current) return
      const wait = new AbortController()
      removalWaitRef.current = wait
      setRemovalPending(true)
      setRemovalError(null)
      try {
        await remove(target.id, { signal: wait.signal })
        if (!wait.signal.aborted) setPendingRemoval(null)
      } catch (error) {
        if (!wait.signal.aborted) {
          // Empty chats skip confirmation, not error reporting or safe retry.
          if (silent) setPendingRemoval(target)
          setRemovalError(errText(error))
        }
      } finally {
        if (removalWaitRef.current === wait) {
          removalWaitRef.current = null
          setRemovalPending(false)
        }
      }
    },
    [remove],
  )

  const requestRemoval = useCallback(
    async (id: string) => {
      if (removalWaitRef.current || previewWaitRef.current) return
      const conversation = conversations.find((item) => item.id === id)
      if (!conversation) {
        // Already gone (e.g. session::on-deleted): drop only this id's stale
        // preview error so its alert and Try again cannot stick around.
        setPreviewError((current) => (current?.id === id ? null : current))
        return
      }
      const request = Symbol(id)
      previewWaitRef.current = request
      setCheckingRemoval(true)
      setPreviewError(null)
      setRemovalError(null)
      try {
        const preview = await getRemovalPreview(conversation)
        if (previewWaitRef.current !== request) return
        previewWaitRef.current = null
        setCheckingRemoval(false)
        if (preview.empty) {
          await performRemoval(preview, true)
        } else {
          setPendingRemoval(preview)
        }
      } catch (error) {
        if (previewWaitRef.current !== request) return
        previewWaitRef.current = null
        setCheckingRemoval(false)
        setPreviewError({ id, message: errText(error) })
      }
    },
    [conversations, performRemoval],
  )

  const cancelRemoval = useCallback(() => {
    if (removalWaitRef.current) return
    setPendingRemoval(null)
    setRemovalError(null)
  }, [])

  // The dialog stays open (busy) until the deletion is confirmed, and says
  // why when it isn't; its confirm control then tries again.
  const confirmRemoval = useCallback(async () => {
    const target = pendingRemoval
    if (!target || removalWaitRef.current) return
    const wait = new AbortController()
    removalWaitRef.current = wait
    setRemovalPending(true)
    setRemovalError(null)
    try {
      await remove(target.id, { signal: wait.signal })
    } catch (error) {
      if (!wait.signal.aborted) {
        throw new Error(`The deletion wasn't confirmed: ${errText(error)}`)
      }
    } finally {
      if (removalWaitRef.current === wait) {
        removalWaitRef.current = null
        setRemovalPending(false)
      }
    }
  }, [pendingRemoval, remove])

  const removalAction = pendingRemoval?.hasRunningWork
    ? 'Stop and delete'
    : 'Delete'
  const removalProgress = pendingRemoval?.hasRunningWork
    ? 'Stopping and deleting…'
    : 'Deleting…'

  // Narrow: one page at a time — the session list, or the open chat.
  // With no active conversation the list is the only meaningful page.
  const showList =
    !pinned && (!narrow || narrowView === 'list' || !displayedConversation)
  // A finished chat a live observer will notify reads as waiting, not idle.
  // An empty new chat says what waits too, also where the list is away.
  const mayBeNew =
    displayedConversation !== undefined &&
    displayedConversation !== null &&
    !displayedConversation.started &&
    !displayedConversation.parentId
  const showsWaiting = showList || mayBeNew
  const observerWaiting = useObserverWaiting(backend, showsWaiting)
  const needs = useNeedsYou(backend, showsWaiting)
  const listedConversations = useConversationsWithNeeds(
    useConversationsWithWaiting(conversations, observerWaiting),
    needs,
  )
  const showChat =
    pinned ||
    !narrow ||
    (narrowView === 'chat' && Boolean(displayedConversation))
  // A reply or a failure that landed while the reader was elsewhere stays
  // marked until they open the chat; a phone's list is elsewhere too.
  const shows = showChat && visible && displayedId ? displayedId : null
  const onScreen = useChatsOnScreen(shows)
  const finishedUnseen = useFinishedUnseen(conversations, onScreen)
  const seenFailures = useSeenFailures(
    conversations,
    onScreen,
    connectionState === 'connected' && !conversationsLoading,
  )

  const newChat = showChat && mayBeNew
  // An empty answer while the harness starts says nothing yet.
  const needsKnown =
    !backend.listNeedsYou || chatCaps.folders || !!needs.items?.length
  const [listRead, setListRead] = useState(false)
  // A reconnect reads the list again: the rows stay meanwhile.
  if (!listRead && !conversationsLoading && !conversationsError) {
    setListRead(true)
  }
  const hasMoreChats = conversationsHasMore
  const newChatFacts = useMemo(() => {
    // Until the list was read once nobody is taken for somebody new.
    if (!newChat || !listRead) return null
    // The list is its newest page: more behind it is somebody's as well.
    if (!hasMoreChats && !hasUsedChats(conversations)) return undefined
    // A column that is one chat's has no place to open another.
    if (pinned) return null
    return {
      conversations: listedConversations,
      finishedUnseen,
      seenFailures,
      // A backend that can't be asked has nothing to add.
      needs: !needsKnown ? undefined : backend.listNeedsYou ? needs.items : [],
      inSight: onScreen,
    }
  }, [
    newChat,
    listRead,
    hasMoreChats,
    pinned,
    conversations,
    listedConversations,
    finishedUnseen,
    seenFailures,
    backend.listNeedsYou,
    needsKnown,
    needs.items,
    onScreen,
  ])

  return (
    <div
      ref={(node) => {
        surfaceRef.current = node
        rootRef(node)
      }}
      className={cn(
        'chat-surface relative flex min-h-0 min-w-0 flex-1 flex-col font-inter',
        NEUTRAL_SURFACE,
      )}
      onPointerDownCapture={claimLead}
      onFocusCapture={claimLead}
    >
      <ImportConversationsDialog
        open={importOpen}
        onOpenChange={setImportOpen}
        onImported={handleSelect}
      />
      {chatProjects.available ? (
        <ProjectDialogHost
          projects={chatProjects.projects}
          conversations={conversations}
        />
      ) : null}
      {/* Claude Code accounts (chat-projects §4.3.1): the picker's "Open in
          Settings", the account chip and the limit card's Other…. */}
      <ClaudeAccountsDialogHost />
      {/* Without the IDE worker no chat has a folder, so nothing to ask. */}
      {realBackend && (shellAvailable || shellLoading) ? (
        <AskProject
          ref={askProjectRef}
          conversations={conversations}
          shownId={displayedId}
          pane={surfaceRef}
          ready={shellAvailable}
          drafts={drafts}
          onWorkingDir={setWorkingDir}
          onNoProject={chooseNoProject}
          onMoveToProject={moveToProject}
          onOpenDialog={openNewChatDialog}
          onStartAnother={startAnotherChat}
        />
      ) : null}
      <NewChatDialog
        open={newChatOpen}
        start={newChatStart}
        onOpenChange={setNewChatOpen}
        modelOptions={modelOptions}
        catalogLoading={catalogLoading}
        onCreate={handleNewChat}
        onOpenFull={openChatUnsent}
      />
      <ConversationLoadNotice
        loading={conversationsLoading && connectionState === 'connected'}
        error={
          conversationsError ||
          (displayedId ? conversationLoadErrors?.[displayedId] : null)
        }
        onRetry={retryConversations}
      />
      <div
        className={`flex flex-1 min-h-0 min-w-0${panelSide === 'right' ? ' flex-row-reverse' : ''}`}
      >
        {showList ? (
          <PageSidebar
            // learn-iii-conversations: tour anchor (workers/learn-iii). Do not remove.
            className={cn(
              'learn-iii-conversations bg-sidebar',
              /* The hairline where the list meets the chat. */
              'border-border',
              panelSide === 'right' ? 'border-l' : 'border-r',
            )}
            label="Chats"
            side={panelSide}
            storageKey="console:chat:conversations"
            defaultWidth={220}
            minWidth={160}
            maxWidth={420}
            collapsible
            resizable
            narrow={narrow}
            /* The toggle ends the top row on the edge facing the chat;
 Search, the view options and New chat share its row in the sidebar. */
            togglePlacement="inner"
            /* Level with that row, which sits 6px lower than the default one. */
            toggleClassName="top-3.5"
            /* The shadcn sidebar trigger: one panel glyph for both states,
 on the edge the pane hugs, at the nav rows' 16px stroke. */
            toggleIcons={
              panelSide === 'right'
                ? { expanded: PanelRight, collapsed: PanelRight }
                : { expanded: PanelLeft, collapsed: PanelLeft }
            }
            /* No title row: Search shares the toggle's row, so the list
               starts at the top instead of under an empty band. */
            headerRow={false}
            collapsedActions={
              <>
                <IconButton
                  label="New chat"
                  tooltipSide={panelSide === 'left' ? 'right' : 'left'}
                  onClick={(event) =>
                    event.shiftKey ? openNewChatBeside() : openNewChat()
                  }
                  size="sm"
                >
                  <SquarePen aria-hidden />
                </IconButton>
                <TerminalSessionsButton
                  side={panelSide === 'left' ? 'right' : 'left'}
                  onOpened={handleSelect}
                />
              </>
            }
          >
            <ConversationSidebar
              conversations={listedConversations}
              modelOptions={modelOptions}
              finishedUnseen={finishedUnseen}
              seenFailures={seenFailures}
              activeId={displayedId ?? null}
              narrow={narrow}
              toggleGutter={
                narrow ? undefined : panelSide === 'right' ? 'left' : 'right'
              }
              onCreate={openNewChat}
              onCreateBeside={beside ? () => openNewChatBeside() : undefined}
              onClose={
                narrow && !pinned && displayedConversation
                  ? () => {
                      setOpened(({ id }) => ({ id, caret: true }))
                      setNarrowView('chat')
                    }
                  : undefined
              }
              onAddProject={() => requestPaletteOpen({ page: 'add-project' })}
              onCreateInProject={handleProjectAdded}
              onImport={() => setImportOpen(true)}
              notice={
                <TerminalSessionsNotice
                  narrow={narrow}
                  onOpened={handleSelect}
                />
              }
              onSelect={handleSelect}
              onDropFiles={(id, files) => {
                // Open in another pane, it has them there: a second composer
                // here would not.
                if (!attachToChat(id, files)) handleSelect(id)
              }}
              onLoadMore={
                conversationsHasMore ? loadMoreConversations : undefined
              }
              single={conversationsLoading ? undefined : singleConversations}
              onRename={rename}
              onRemove={requestRemoval}
              onDiscardDraft={handleDiscardDraft}
              chatProjects={
                chatProjects.available && chatProjects.loaded
                  ? chatProjects.projects
                  : undefined
              }
              defaultFolder={defaultFolder}
              onSaveDetails={saveDetails}
              onMoveToProject={moveToProject}
              onEditProject={(projectId) => requestProjectDialog({ projectId })}
            />
          </PageSidebar>
        ) : null}

        {showChat && !pinned ? (
          <BackgroundNotices onOpen={handleSelect} />
        ) : null}
        {showChat && displayedConversation ? (
          <ChatView
            key={displayedConversation.id}
            conversation={displayedConversation}
            backend={backend}
            modelOptions={modelOptions}
            catalogLoading={catalogLoading}
            density={density}
            visible={visible}
            // The header is the chat's title: no tab row. Chats switch from
            // the sidebar or the palette (⌘K), so the title gets the room.
            panelTitle={displayedConversation.title || 'New chat'}
            onRequestClose={onRequestClose}
            commands={commands}
            onBack={narrow && !pinned ? handleBack : undefined}
            onUpdateModel={setModel}
            onUpdateThinkingLevel={setThinkingLevel}
            onUpdateSpeed={setSpeed}
            onUpdateWorkingDir={setWorkingDir}
            onStartNewChat={handleNewChat}
            onOpenNewChat={openChatUnsent}
            onOpenNextChat={pinned || !realBackend ? undefined : openNextChat}
            observerWaiting={observerWaiting}
            onAppendMessage={appendMessage}
            onPatchMessage={updateMessage}
            onCompactConversation={compactConversation}
            asideSide={panelSide === 'right' ? 'left' : 'right'}
            newChatFacts={newChatFacts}
            onOpenChat={handleSelect}
            takesCaret={opened.caret}
            onUsed={waiting ? keepStandIn : undefined}
          />
        ) : !narrow || pinned ? (
          <section className="flex-1 flex flex-col min-w-0 min-h-0">
            <PageHeader title="Chat" onClose={onRequestClose} />
            {pinned &&
            connectionState === 'connected' &&
            !(conversationId && missingConversationIds.has(conversationId)) ? (
              <div
                aria-live="polite"
                className="min-h-0 flex-1 overflow-hidden"
              >
                <ConversationSkeleton />
              </div>
            ) : (
              <div className="flex-1 flex flex-col items-center justify-center gap-4">
                <div className="font-sans text-base text-ink-faint">
                  {pinned
                    ? connectionState === 'connected'
                      ? 'Chat not found.'
                      : 'Waiting for the session connection…'
                    : 'No chat selected.'}
                </div>
                {pinned ? null : (
                  <Button variant="primary" onClick={openNewChat}>
                    New chat
                  </Button>
                )}
              </div>
            )}
          </section>
        ) : null}
      </div>
      {checkingRemoval || (removalPending && !pendingRemoval) ? (
        <StatusPanel
          role="status"
          headline={checkingRemoval ? 'Checking chat…' : 'Deleting…'}
        />
      ) : null}
      {previewError ? (
        <StatusPanel
          variant="alert"
          role="alert"
          headline="Could not check this chat."
          detail={previewError.message}
          action={
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void requestRemoval(previewError.id)}
            >
              Try again
            </Button>
          }
        />
      ) : null}
      <ConfirmDialog
        open={pendingRemoval !== null}
        onOpenChange={(open) => {
          if (!open) cancelRemoval()
        }}
        title={`${removalAction} chat?`}
        description={
          pendingRemoval ? (
            <>
              {pendingRemoval.hasChildren
                ? 'This chat and its subagent chats will be permanently deleted.'
                : 'This chat will be permanently deleted.'}{' '}
              {pendingRemoval.hasRunningWork
                ? 'Running work will be stopped first. '
                : null}
              {pendingRemoval.parentId
                ? 'The parent will be notified, not stopped or deleted. '
                : null}
              This cannot be undone.
            </>
          ) : null
        }
        confirmLabel={removalAction}
        busyLabel={removalProgress}
        error={removalError}
        tone="danger"
        onConfirm={confirmRemoval}
      />
    </div>
  )
}
