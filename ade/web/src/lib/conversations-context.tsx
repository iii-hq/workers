import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { DEFAULT_AGENT_ID } from '@/components/chat/agent-defaults'
import {
  type PromptChatApi,
  startExamplePrompt,
} from '@/components/onboarding/example-prompt'
import {
  isApprovalGateAvailable,
  useApprovalGateStatus,
} from '@/hooks/use-approval-gate-status'
import {
  type ConversationsApi,
  startingModel,
  useConversationOpener,
  useConversations,
} from '@/hooks/use-conversations'
import {
  type HarnessStatus,
  isHarnessAvailable,
  useHarnessStatus,
} from '@/hooks/use-harness-status'
import { isMemoryAvailable, useMemoryStatus } from '@/hooks/use-memory-status'
import { useModelPickerSource } from '@/hooks/use-model-picker-source'
import { useScreenWakeLock } from '@/hooks/use-screen-wake-lock'
import {
  isSessionManagerAvailable,
  useSessionManagerStatus,
} from '@/hooks/use-session-manager-status'
import { isShellAvailable, useShellStatus } from '@/hooks/use-shell-status'
import { isWorkerPresent, useWorkerPresence } from '@/hooks/use-worker-presence'
import {
  isWorktreeAvailable,
  useWorktreeStatus,
} from '@/hooks/use-worktree-status'
import type { ChatBackend } from '@/lib/backend'
import { getDefaultBackend } from '@/lib/backend'
import { hasWorkingConversation } from '@/lib/chat-activity'
import { SIDE_CHAT_KEEP_KEY, SIDE_CHAT_QUESTION_KEY } from '@/lib/chat-aside'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { requestChatShown } from '@/lib/chat-requests'
import { chatWindowSession } from '@/lib/chat-window-identity'
import { saveDraftsWith } from '@/lib/chat-window-leaving'
import type { ChatWindowTarget } from '@/lib/chat-window-target'
import type { ChatWindows } from '@/lib/chat-windows'
import { ChatWindowsProvider } from '@/lib/chat-windows-context'
import { requestComposerFocus } from '@/lib/composer-insert'
import { composerModelFor } from '@/lib/composer-model'
import { startDecisionSideChatLifetime } from '@/lib/decision-side-chat-lifetime'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import { setMentionSessionOpener } from '@/lib/mentions/open-session'
import {
  type ProviderListEntry,
  preferredStartingModel,
  refreshProviderModels,
  retryXaiModels,
} from '@/lib/models-catalog'
import { loadLastModel } from '@/lib/storage'
import { getChatMessageFocus } from '@/lib/trace-links'
import { type ConversationAdapter, startUiLoader } from '@/lib/ui-loader'
import type { ModelOption } from '@/types/chat'
import type { ConsoleApi } from '@/types/injectable-ui'

const backend = getDefaultBackend()

interface ConversationsContextValue extends ConversationsApi {
  backend: ChatBackend
  /**
   * Select a conversation AND ask the host to place the chat pane — the
   * programmatic "open this session" other screens use (e.g. a trace's
   * open-session button). Same behavior as an injected page's
   * `ConversationAdapter.selectConversation`.
   */
  openConversation: (sessionId: string) => void
  modelOptions: ModelOption[]
  catalogLoading: boolean
  /** Providers present as harness workers (configured or not). */
  presentProviders: ProviderListEntry[]
  /**
   * Ask every present provider that supports model listing to re-pull its
   * upstream model list, then re-read the catalog so the picker reflects the
   * refreshed models.
   */
  refreshModels: (providerId?: string) => Promise<void>
  refreshingModels: boolean
  /** The model a new chat on iii starts on right now (the last one used, else the list's best). */
  newChatModel: () => string | null
  /**
   * Presence of the `harness` worker plus the in-app install lifecycle.
   * Powers the chat empty state (install / configure / ready). Only live on
   * the real backend.
   */
  harnessStatus: HarnessStatus
  /**
   * Whether the optional standalone `approval-gate` worker is connected. Gates
   * all approval UI + `approval::*` RPC: false → the gate isn't installed, so
   * the console hides the permission-mode picker and runs calls ungated rather
   * than calling a function nobody hosts. Only meaningful on the real backend.
   */
  approvalGateAvailable: boolean
  /** `false`: this engine keeps no sessions, so nobody can look a chat up. */
  sessionsAvailable: boolean
  /**
   * Whether the optional `shell` worker is connected. Gates the chat
   * working-directory picker + status banner: the picker browses via the
   * shell-served `coder::*` functions and the chosen dir scopes shell exec/file
   * calls, so with shell absent the controls would call functions that don't
   * exist. Only meaningful on the real backend.
   */
  shellAvailable: boolean
  /**
   * The shell presence probe is still in flight: the composer keeps the
   * folder chip's place (disabled) rather than adding it when the answer
   * lands and pushing the input down.
   */
  shellLoading?: boolean
  /**
   * Whether the optional `worktree` worker is connected. Gates the picker's
   * worktrees tab, the working-directory worktree badge, claim/release, and
   * the landed / land-blocked live events. Only meaningful on the real
   * backend.
   */
  worktreeAvailable: boolean
  /**
   * Whether the optional `memory` worker is connected. Gates the Memory
   * page nav entry and its `memory::*` RPC. Only meaningful on the real
   * backend.
   */
  memoryAvailable: boolean
  /**
   * Whether the optional `github` worker is connected. Gates the pull
   * requests in the chat's side panel.
   */
  githubAvailable: boolean
  /** Whether the optional `kanban` worker is connected: the tickets there. */
  kanbanAvailable: boolean
  /** Open a chat pinned to this session without replacing the current chat. */
  openConversationInPanel: (sessionId: string) => void
}

const ConversationsContext = createContext<ConversationsContextValue | null>(
  null,
)

export interface InjectableUiRuntime {
  client: IiiClient
  api: ConsoleApi
}

interface ConversationsProviderProps {
  children: ReactNode
  injectableUiRuntime?: Promise<InjectableUiRuntime>
  /** Called when an injected page asks for a conversation, so the host can
 place the chat pane when none is open. */
  onConversationRequested?: (sessionId: string) => void
  /** Called when chat UI requests a dedicated, session-pinned panel. */
  onConversationPanelRequested?: (sessionId: string) => void
  /** The chats in windows of their own (`lib/chat-windows.ts`). */
  chatWindows?: ChatWindows
  /** Another window sent something other than a chat to show here. */
  onShowTarget?: (target: Exclude<ChatWindowTarget, { kind: 'chat' }>) => void
}

/**
 * Hoists conversation + model-picker state above the route boundary so that
 * the `#/chat` page and the side-by-side `ChatDock` can render the same
 * conversations without re-instantiating storage state or duplicating
 * streaming controllers.
 */
export function ConversationsProvider({
  children,
  injectableUiRuntime,
  onConversationRequested,
  onConversationPanelRequested,
  chatWindows,
  onShowTarget,
}: ConversationsProviderProps) {
  const harnessStatus = useHarnessStatus(backend.id === 'real')
  const harnessAvailable = isHarnessAvailable(harnessStatus)
  const chatCapabilities = useChatCapabilities(backend.id === 'real')
  const approvalGateAvailable = isApprovalGateAvailable(
    useApprovalGateStatus(backend.id === 'real'),
  )
  const shellStatus = useShellStatus(backend.id === 'real')
  const shellAvailable = isShellAvailable(shellStatus)
  const worktreeAvailable = isWorktreeAvailable(
    useWorktreeStatus(backend.id === 'real'),
  )
  const memoryAvailable = isMemoryAvailable(
    useMemoryStatus(backend.id === 'real'),
  )
  const githubAvailable = isWorkerPresent(
    useWorkerPresence({
      workerName: 'github',
      watchFnId: 'ade::github-watch',
      enabled: backend.id === 'real',
    }),
  )
  const kanbanAvailable = isWorkerPresent(
    useWorkerPresence({
      workerName: 'kanban',
      watchFnId: 'ade::kanban-watch',
      enabled: backend.id === 'real',
    }),
  )
  const {
    modelOptions,
    catalogKeys,
    catalogLoading,
    presentProviders,
    refresh,
  } = useModelPickerSource(backend.id, harnessAvailable, {
    // The model list is iii's (chat harnesses D15): through the harness when
    // the engine has it, else llm-router as before.
    viaHarness: chatCapabilities.harnessModels,
  })
  // Conversations are backed by the session-manager worker on the real
  // backend; mocks stay in-memory. A real backend WITHOUT session-manager
  // (an engine + console with no agent stack) stays in-memory too: every
  // `session::*` read there is a guaranteed `Function not found`, and the
  // store's retry timers turned that into ~30 engine error lines a minute
  // per open conversation. Presence flips live when the worker is added.
  const sessionManagerAvailable = isSessionManagerAvailable(
    useSessionManagerStatus(backend.id === 'real'),
  )
  const preferredModel = useMemo(
    () => preferredStartingModel(presentProviders, new Set(catalogKeys)),
    [presentProviders, catalogKeys],
  )
  const api = useConversations(
    catalogKeys,
    !catalogLoading,
    backend.id === 'real' && sessionManagerAvailable,
    preferredModel,
  )

  // Hoisted above workspace routes: switching panels must not release a
  // running chat/subagent, but stale offline statuses must not hold a lock.
  useScreenWakeLock(
    hasWorkingConversation(
      api.conversations,
      api.connectionState === 'connected',
    ),
  )

  const [refreshingModels, setRefreshingModels] = useState(false)
  const refreshModels = useCallback(
    async (providerId?: string) => {
      if (!harnessAvailable) return
      setRefreshingModels(true)
      try {
        if (backend.id === 'real') {
          // Refresh the present providers that can list models. With no present
          // providers this is a no-op for discovery; the catalog re-read below
          // still runs.
          const ids = presentProviders
            .filter((p) => p.supports_model_listing)
            .map((p) => p.id)
          if (providerId === 'xai') await retryXaiModels()
          else await refreshProviderModels(providerId ? [providerId] : ids)
        }
        await refresh()
      } finally {
        setRefreshingModels(false)
      }
    },
    [harnessAvailable, refresh, presentProviders],
  )

  const selectConversationRef = useRef(api.select)
  selectConversationRef.current = api.select
  const createNewRef = useRef(api.createNew)
  createNewRef.current = api.createNew
  const conversationsRef = useRef(api.conversations)
  conversationsRef.current = api.conversations
  // By id, archived conversations included (a pinned panel shows one).
  const conversationRecordsRef = useRef(api.conversationRecords)
  conversationRecordsRef.current = api.conversationRecords
  const decisionCopies = api.conversations
    .filter(
      (conversation) =>
        typeof conversation.sessionMetadata?.[SIDE_CHAT_QUESTION_KEY] ===
        'string',
    )
    .map(
      (conversation) =>
        `${conversation.id}:${conversation.sessionMetadata?.[SIDE_CHAT_KEEP_KEY] === true}`,
    )
    .sort()
    .join(',')
  // biome-ignore lint/correctness/useExhaustiveDependencies: changed copy ids restart reconciliation after the directory refreshes.
  useEffect(() => {
    if (
      backend.id !== 'real' ||
      !sessionManagerAvailable ||
      api.conversationsLoading
    )
      return
    let active = true
    let stop: (() => void) | undefined
    void getIiiClient()
      .then((client) => {
        if (active)
          stop = startDecisionSideChatLifetime(
            client,
            () => conversationsRef.current,
            api.remove,
          )
      })
      .catch(() => {})
    return () => {
      active = false
      stop?.()
    }
  }, [
    decisionCopies,
    sessionManagerAvailable,
    api.conversationsLoading,
    api.remove,
  ])
  const activeIdRef = useRef(api.activeId)
  activeIdRef.current = api.activeId
  /** The model a new chat starts on right now, read at call time. */
  const startingModelRef = useRef<() => string | null>(() => null)
  startingModelRef.current = () =>
    startingModel(
      loadLastModel(),
      catalogKeys.length > 0 ? new Set(catalogKeys) : null,
      preferredModel,
      catalogKeys[0] ?? null,
    )
  const conversationRequestedRef = useRef(onConversationRequested)
  conversationRequestedRef.current = onConversationRequested
  const conversationPanelRequestedRef = useRef(onConversationPanelRequested)
  conversationPanelRequestedRef.current = onConversationPanelRequested
  /** Chats started in this page: no other window has them before a message. */
  const startedHereRef = useRef(new Set<string>())
  const openConversationInPanel = useCallback((sessionId: string) => {
    const id = sessionId.trim()
    if (!id) return
    if (conversationPanelRequestedRef.current) {
      conversationPanelRequestedRef.current(id)
      return
    }
    // Standalone/story renders have no workspace controller; retain the old
    // selectable-chat behavior as a graceful fallback.
    selectConversationRef.current(id)
    requestChatShown(id)
    conversationRequestedRef.current?.(id)
  }, [])
  const conversationAdapterRef = useRef<ConversationAdapter | null>(null)
  if (!conversationAdapterRef.current) {
    conversationAdapterRef.current = {
      selectConversation(sessionId) {
        const id = sessionId.trim()
        if (!id) return
        // A chat's own window shows that chat, and one started from it beside
        // it. Any other opens elsewhere.
        const own = chatWindowSession()
        if (own !== null) {
          if (id === own || startedHereRef.current.has(id))
            openConversationInPanel(id)
          else {
            const focus = getChatMessageFocus()
            const entryId = focus?.sessionId === id ? focus.entryId : undefined
            void chatWindows?.goTo({ kind: 'chat', id, entryId })
          }
          return
        }
        selectConversationRef.current(id)
        // Selecting is only half of it: a page that started a turn wants the
        // operator to see it, and the chat pane may not be on screen at all.
        requestChatShown(id)
        conversationRequestedRef.current?.(id)
      },
      openConversation: openConversationInPanel,
      openDraft(draft, options) {
        const previous = activeIdRef.current
        const id = createNewRef.current(
          options?.show === false ? { ...draft, placed: true } : draft,
        )
        startedHereRef.current.add(id)
        // `show: false`: the caller places the draft itself (a side chat beside its page), so the main chat
        // keeps the conversation it was showing.
        if (options?.show === false) {
          if (previous && previous !== id)
            selectConversationRef.current(previous)
          return id
        }
        if (chatWindowSession() !== null) openConversationInPanel(id)
        else {
          requestChatShown(id)
          conversationRequestedRef.current?.(id)
        }
        window.requestAnimationFrame(requestComposerFocus)
        return id
      },
      composerModel(conversationId) {
        const requested = conversationId?.trim()
        return composerModelFor(
          conversationRecordsRef.current ?? conversationsRef.current,
          requested || activeIdRef.current,
          startingModelRef.current(),
        )
      },
      startChat(request) {
        const text = request.text.trim()
        if (!text)
          return Promise.reject(new Error('startChat: text is required'))
        const api = promptChatApiRef.current
        if (!api) return Promise.reject(new Error('startChat: no chat store'))
        return startExamplePrompt(api, {
          title: text,
          agent: request.agent?.trim() || DEFAULT_AGENT_ID,
          prompt: text,
          models: request.models ?? [],
        })
      },
    }
  }
  // What a worker-started chat needs from the store, as the wizard's example
  // prompts use it; a ref, so the adapter above (made once) sees the latest.
  const promptChatApiRef = useRef<PromptChatApi | null>(null)
  promptChatApiRef.current = {
    createNew: (draft) => {
      const id = api.createNew(draft)
      startedHereRef.current.add(id)
      return id
    },
    prefillWorkingDir: api.prefillWorkingDir,
    setAgentProfile: api.setAgentProfile,
    setModel: api.setModel,
    setThinkingLevel: api.setThinkingLevel,
    openConversation: (sessionId) =>
      conversationAdapterRef.current?.selectConversation(sessionId),
    modelOptions,
  }

  useEffect(() => {
    if (!injectableUiRuntime) return
    let active = true
    let stop: (() => void) | undefined
    void injectableUiRuntime
      .then(({ client, api: consoleApi }) => {
        if (!active || !conversationAdapterRef.current) return
        stop = startUiLoader(client, consoleApi, conversationAdapterRef.current)
      })
      .catch(() => undefined)
    return () => {
      active = false
      stop?.()
    }
  }, [injectableUiRuntime])

  // An archived conversation opens in a panel of its own (chat-archive §7).
  const openConversation = useConversationOpener({
    conversations: api.conversations,
    conversationRecords: api.conversationRecords,
    activeId: api.activeId,
    select: (sessionId) =>
      conversationAdapterRef.current?.selectConversation(sessionId),
    openInPanel: openConversationInPanel,
  })
  // A chat's own window becomes another one by a reload: not before these are
  // saved.
  useEffect(() => saveDraftsWith(api.saveDrafts), [api.saveDrafts])
  // A `@session(id=…)` pill anywhere in the tab opens its chat through this.
  useEffect(() => setMentionSessionOpener(openConversation), [openConversation])
  // Those pills show the chat's title as it is now, so a rename reaches them.
  useEffect(
    () =>
      publishLiveMentionViews(
        'session',
        chatMentionViews(api.conversationRecords),
      ),
    [api.conversationRecords],
  )
  useEffect(() => () => publishLiveMentionViews('session', new Map()), [])

  const value: ConversationsContextValue = {
    ...api,
    backend,
    openConversation,
    modelOptions,
    catalogLoading,
    presentProviders,
    refreshModels,
    refreshingModels,
    newChatModel: () => startingModelRef.current(),
    harnessStatus,
    approvalGateAvailable,
    sessionsAvailable: sessionManagerAvailable,
    shellAvailable,
    shellLoading: shellStatus.loading,
    worktreeAvailable,
    memoryAvailable,
    githubAvailable,
    kanbanAvailable,
    openConversationInPanel,
  }

  return (
    <ConversationsContext.Provider value={value}>
      {chatWindows ? (
        <ChatWindowsProvider
          windows={chatWindows}
          store={value}
          onShow={onShowTarget}
        >
          {children}
        </ChatWindowsProvider>
      ) : (
        children
      )}
    </ConversationsContext.Provider>
  )
}

export function useConversationsCtx(): ConversationsContextValue {
  const ctx = useContext(ConversationsContext)
  if (!ctx) {
    throw new Error(
      'useConversationsCtx must be used inside <ConversationsProvider>',
    )
  }
  return ctx
}

/**
 * Non-throwing variant for components that may render outside the provider
 * (e.g. Storybook). Returns `null` when there is no surrounding provider.
 */
export function useConversationsCtxOptional(): ConversationsContextValue | null {
  return useContext(ConversationsContext)
}
