import {
  Info,
  PanelRight,
  PanelRightClose,
  Sidebar,
  TriangleAlert,
} from '@iii-workers/icons'
import {
  type ReactNode,
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { flushSync } from 'react-dom'
import { FilesystemAccessDialog } from '@/components/permissions/FilesystemAccessDialog'
import type { FilesystemAccessAction } from '@/components/permissions/FilesystemAccessPrompt'
import { ProjectDot } from '@/components/projects/ProjectDot'
import { requestProjectDialog } from '@/components/projects/project-dialog-request'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Button } from '@/components/ui/Button'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { IconButton } from '@/components/ui/IconButton'
import { LiveRegion } from '@/components/ui/LiveRegion'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import { PageHeader } from '@/components/ui/PageChrome'
import { Pressable } from '@/components/ui/Pressable'
import { StatusDot } from '@/components/ui/StatusDot'
import { StatusPanel } from '@/components/ui/StatusPanel'
import { useApprovalSettings } from '@/hooks/use-approval-settings'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import {
  harnessStartingModel,
  hasOnlyNotices,
  uid,
} from '@/hooks/use-conversations'
import { useFilesystemGrants } from '@/hooks/use-filesystem-grants'
import { useFunctionsCatalog } from '@/hooks/use-functions-catalog'
import {
  harnessComposerPlaceholder,
  isChatBlockedByHarness,
  isHarnessAvailable,
} from '@/hooks/use-harness-status'
import { useLiveAnnouncer } from '@/hooks/use-live-announcer'
import {
  DESKTOP_POINTER_QUERY,
  MOBILE_LAYOUT_QUERY,
  useMediaQuery,
  WIDE_HEADER_QUERY,
} from '@/hooks/use-media-query'
import { useModelPickerSource } from '@/hooks/use-model-picker-source'
import { useProviderAccountsValue } from '@/hooks/use-provider-accounts-value'
import { useSideChatParent } from '@/hooks/use-side-chat-parent'
import { useTurnAutocompact } from '@/hooks/use-turn-autocompact'
import { useWorktreeBinding } from '@/hooks/use-worktree-binding'
import { useWorktreeEvents } from '@/hooks/use-worktree-events'
import { expandAttachments } from '@/lib/attachments'
import {
  type DraftAttachmentChange,
  type DraftPlaces,
  withLateFiles,
} from '@/lib/attachments/draft-attachments'
import {
  hydrateDraftAttachments,
  needsHydration,
} from '@/lib/attachments/draft-hydrate'
import { shiftOffsets } from '@/lib/attachments/placement'
import {
  type FileBlock,
  hasStorableAttachments,
  linkStoredAttachments,
  uploadAttachments,
} from '@/lib/attachments/store'
import {
  SECTION_LABEL as AUTOCOMPACT_LABEL,
  chipText as autocompactChipText,
  conversationAutocompact,
  effectiveTokens,
} from '@/lib/autocompact'
import type { ChatBackend } from '@/lib/backend'
import { approvalBelongsToConversationTree } from '@/lib/backend/approval-events-live'
import { approveAlways } from '@/lib/backend/approval-settings'
import {
  CLAUDE_CODE_PROVIDER,
  parseAccountsError,
  refreshClaudeAccounts,
  retryTurn,
  setConversationAccount,
  setGlobalAccount,
  useClaudeAccounts,
} from '@/lib/backend/claude-accounts'
import { contextItemCount, useContextItems } from '@/lib/backend/context-items'
import {
  getTurnStatus,
  type HarnessImageBlock,
  predictedUserEntryId,
} from '@/lib/backend/harness-send'
import {
  mergeFiredObservers,
  type SessionObserverInfo,
} from '@/lib/backend/observers'
import { NO_PROJECT, tildePath } from '@/lib/backend/projects'
import {
  type SessionObserverLoader,
  startSessionObserverLoader,
} from '@/lib/backend/session-observer-loader'
import type {
  ApprovalStreamEvent,
  CompactResult,
  ContextUsageReport,
  PickedModel,
  ResumeOptions,
} from '@/lib/backend/types'
import { isWaitingOnAnswer, WAITING_ON_ANSWER_LABEL } from '@/lib/chat-activity'
import {
  AskInSideChatContext,
  dismissedPullRequests,
  findSideChat,
  SIDE_CHAT_LOCK_HINT,
  SIDE_CHAT_QUOTES_KEY,
  type SideChatMark,
  type SideChatQuote,
  SideChatQuotesContext,
  SideChatRepliesContext,
  selectionQuote,
  sideChatMessages,
  sideChatQuote,
  sideChatQuotes,
  sideChatRows,
  useQuoteHighlights,
} from '@/lib/chat-aside'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { handoffMessage, summarizeForHandoff } from '@/lib/chat-handoff'
import { ACCOUNT_ROW_LABEL, globalRefusal } from '@/lib/claude-accounts-words'
import {
  claimDraftSend,
  draftSendIsMessage,
  requestComposerFocus,
} from '@/lib/composer-insert'
import {
  chatAccountResolution,
  lockedAccountOf,
  type TurnAccountRef,
} from '@/lib/conversation-account'
import {
  effectiveModel as effectiveModelOf,
  effectiveProvider,
} from '@/lib/conversation-provider'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { syncEditorWorkspace } from '@/lib/editor-sync'
import { errorCode, errText } from '@/lib/errors'
import type { FileMentionRef } from '@/lib/file-mention-token'
import { expandFileMentions, parseFileMentions } from '@/lib/file-mentions'
import { ChatFileNavigation, openChatFile } from '@/lib/file-navigation'
import { createWorkspaceFileSearch } from '@/lib/file-search'
import { loadFollowUp, useFollowUp, waitsForTurn } from '@/lib/follow-up'
import { formatStopReason } from '@/lib/format-stop-reason'
import {
  armFreshSession,
  type SendInOrder,
  saidSinceFresh,
  sendInOrder,
  useFreshSession,
} from '@/lib/fresh-session'
import {
  ALL_HARNESS_CAPABILITIES,
  compactIsCommand,
  DEFAULT_HARNESS_ID,
  harnessEntry,
  harnessSwitchBlock,
  refreshHarnessCatalog,
  useHarnessCatalog,
} from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'
import { bindingMatchesEvent } from '@/lib/keybindings/bindings'
import { matchesKeybinding } from '@/lib/keybindings/registry'
import {
  dismissLimit,
  LockedAccountContext,
  lastTurnFailure,
  limitCardModel,
  limitDismissed,
} from '@/lib/limit-card'
import { linkedExtra, linkedItems, linkHolder } from '@/lib/linked-items'
import { onDraftReplaced } from '@/lib/live-drafts'
import { useMentionProviderRefresh } from '@/lib/mentions/providers'
import {
  type ProviderListEntry,
  preferredStartingModel,
} from '@/lib/models-catalog'
import {
  onboardingWizardAvailable,
  requestOnboardingWizard,
} from '@/lib/onboarding/open'
import {
  forgetEdit,
  type Kept,
  keepEdit,
  keepMessage,
  lastingTab,
  noteEdit,
} from '@/lib/outbox'
import { ProviderAccountsProvider } from '@/lib/provider-accounts'
import { holdReload } from '@/lib/reload-hold'
import { withScreenWakeLock } from '@/lib/screen-wake-lock'
import { useSendKey } from '@/lib/send-key'
import { newMessageId } from '@/lib/session-id'
import { belongsToEntry, isCallSettled } from '@/lib/sessions/entry-mapper'
import { heldCall } from '@/lib/sessions/stored-records'
import {
  CLEAR_COMMAND,
  COMPACT_COMMAND,
  expandSlashInvocations,
  isClearCommand,
  loadedSkillIds,
  parseCompactCommand,
  slashChip,
} from '@/lib/slash-commands'
import { startedByLine } from '@/lib/started-by'
import { loadLastModel, saveNewChatNoProject } from '@/lib/storage'
import { onThinkingLevelChangeRequest } from '@/lib/thinking-level-request'
import {
  CHAT_FOCUS_DROP_GRACE_MS,
  clearChatMessageFocus,
  shouldDropChatFocus,
  useChatMessageFocus,
} from '@/lib/trace-links'
import {
  entryAnchorMessageId,
  turnAnchorMessageId,
  turnFirstEntryId,
} from '@/lib/turn-anchor'
import { KICKOFF_FAILED_PREFIX, SEND_FAILED_CODE } from '@/lib/turn-failure'
import {
  useExtComposerActions,
  useExtComposerControls,
  useExtSessionChips,
  useExtSessionTurnSummaries,
} from '@/lib/ui-slots'
import { isNameOnly, withBytes } from '@/lib/unsent-files'
import { cn } from '@/lib/utils'
import { VOICE_ACTION_ID } from '@/lib/voice-setup'
import {
  activateWorkingDir,
  fetchDefaultWorkingDir,
  fetchNewChatWorkingDir,
  workingDirScopeNotice,
} from '@/lib/working-dir'
import { onWorkingDirectoryChangeRequest } from '@/lib/working-directory-request'
import {
  consoleClaimFor,
  recordConsoleClaim,
  releaseConsoleClaimIfAny,
} from '@/lib/worktree-claims'
import {
  claimWorktree,
  formatLandBlockedNotice,
  formatLandedNotice,
  type WorktreeInfo,
  type WorktreeLandBlockedEvent,
  type WorktreeLandedEvent,
} from '@/lib/worktrees'
import {
  type AgentProfileSnapshot,
  type AssistantMessage,
  type Attachment,
  type Conversation,
  DEFAULT_SPEED,
  DEFAULT_THINKING_LEVEL,
  type FunctionCallMessage,
  type Message,
  type MessagePatch,
  type ModelId,
  type ModelOption,
  type ObserverFiredData,
  type SpeedLevel,
  type SystemMessage,
  type ThinkingLevel,
  type ThoughtMessage,
  type UserMessage,
  type WorkingDirScope,
} from '@/types/chat'
import type {
  ComposerControlProps,
  ComposerControlRegistration,
  PageCommandsApi,
} from '@/types/injectable-ui'
import { AccountDot } from './AccountCard'
import { ActiveSubagentChips } from './ActiveSubagentChips'
import { AgentProfilePicker } from './AgentProfilePicker'
import { subagentName } from './active-subagents'
import { DEFAULT_AGENT_ID, idleComposerPlaceholder } from './agent-defaults'
import {
  optionChanges,
  useAgentOptions,
} from './agent-options/use-agent-options'
import {
  actionRequiredText,
  approvedAlwaysText,
  filesystemDecisionText,
} from './approval-announcements'
import { backgroundHarness } from './background/background-items'
import {
  BackgroundStoreContext,
  useBackgroundStore,
} from './background/background-store'
import { ConversationBackground } from './background/ConversationBackground'
import { useShowBackgroundCall } from './background/use-show-background-call'
import {
  type AsideRequest,
  type AsideTab,
  ChatAside,
  CONTEXT_PANE_SHORTCUT,
  QuoteChip,
  SelectionToolbar,
} from './ChatAside'
import {
  Composer,
  type ComposerSubmitPayload,
  composerControlNodes,
  type HeldDropReason,
} from './Composer'
import { ContextUsage } from './ContextUsage'
import {
  ConversationDetailsDialog,
  type ConversationDetailsSection,
} from './ConversationDetailsDialog'
import { isCaretAtStart } from './caret-at-start'
import { isSessionSubmitBlockedByHydration } from './chat-submit-blocking'
import { ChecklistDock, ChecklistStatus } from './checklist/ChecklistDock'
import { checklistRefreshKey, checklistShown } from './checklist/checklist'
import { useChecklist } from './checklist/use-checklist'
import { requestClaudeAccountsDialog } from './claude-accounts-dialog-request'
import { bindComposerHandoff } from './composer-handoff'
import { FreshSessionBanner } from './FreshSession'
import { HarnessMark } from './HarnessMark'
import { HarnessPicker } from './HarnessPicker'
import {
  canGoNow,
  editableRows,
  editsInPlace,
  orderAfterMove,
  queuedStripRows,
  runsOn,
  sentNowNotice,
} from './held-queue'
import { JUDGE_CONTROL_ID, JudgeSetupPill } from './JudgeSetupPill'
import {
  askWhetherArrived,
  cameBack,
  composerEmptied,
  editWentToDraft,
} from './kept-sends'
import { LimitCard } from './LimitCard'
import { MessageList, resolveEmptyState } from './MessageList'
import { formatModelLabel } from './model-picker-presentation'
import type { NewChatDraft } from './NewChatDialog'
import { beginSend, openSends } from './open-sends'
import { QuestionNotice } from './QuestionNotice'
import { QueuedStrip } from './QueuedStrip'
import type { OffscreenQuestions, QuestionJumps } from './question-jump'
import { isPersonQueuedRow } from './queued-strip'
import { RegisteredObserverStatusProvider } from './RegisteredObserverStatus'
import { type ReplyHarness, ReplyHarnessContext } from './reply-harness'
import { effectiveSpeed, speedOptionsFor } from './SpeedControl'
import { SteerMarksContext, useOncePerRun, useSteerMarks } from './steer-mark'
import {
  beginStop,
  endStop,
  isStopGoingOut,
  onStopGoingOut,
} from './stop-going-out'
import {
  draftWithPulledBack,
  filesWithPulledBack,
  missingFromComposer,
  pullBackQueued,
  pulledBackNotice,
  QUEUE_NOT_CHECKED,
  QUEUE_NOT_HELD,
  type QueuedRow,
  unsureNotice,
} from './stop-queued'
import {
  agentIdForSend,
  DEFAULT_SYSTEM_PROMPT_STATE,
  selectionForSend,
  skillSelectionForSend,
  turnEstablishedFrom,
} from './system-prompt-selection'
import { deriveTurnVisualState } from './turn-visual-state'
import {
  type AwaitingQuestion,
  useAwaitingQuestions,
} from './use-awaiting-questions'
import { useChatCommands } from './use-chat-commands'
import { useHarnessSwitch } from './use-harness-switch'
import { useHeldQueue } from './use-held-queue'
import {
  missingFromDraft,
  useKeptEdit,
  useKeptMessages,
} from './use-kept-messages'
import { useModelSwitch } from './use-model-switch'
import {
  type KeptReason,
  type QueuedEditPayload,
  useQueuedEdits,
} from './use-queued-edits'
import { rowOn, useRepickQueued } from './use-repick-queued'
import { useResume } from './use-resume'
import { stopPutsTextBack } from './use-stop-landed'
import { VoiceSetupMic } from './VoiceSetupMic'
import { WelcomeHandoff } from './WelcomeHandoff'

/**
 * Order the header's injected chips deterministically. The registry appends
 * in registration order, which is worker-CONNECT order — so without this the
 * bar reshuffles itself between restarts. `context` leads (it is the widest
 * and the most-read), the rest sort by id.
 */
function compareChips(a: { id: string }, b: { id: string }): number {
  if (a.id === b.id) return 0
  if (a.id === 'context') return -1
  if (b.id === 'context') return 1
  return a.id < b.id ? -1 : 1
}

function isAbortError(err: unknown): boolean {
  return (
    err instanceof DOMException &&
    (err.name === 'AbortError' || err.code === DOMException.ABORT_ERR)
  )
}

function makeSystemNotice(
  content: string,
  tone: 'info' | 'warn' | 'error' = 'info',
): SystemMessage {
  return { id: uid(), role: 'system', content, tone, createdAt: Date.now() }
}

/** The scope-change row: the plain sentence plus the structured before/after. */
function makeWorkingDirNotice(scope: WorkingDirScope): SystemMessage {
  const notice = workingDirScopeNotice(scope)
  return {
    ...makeSystemNotice(notice.content),
    kind: 'working-dir',
    scope: notice.scope,
  }
}

function formatCompactResult(result: CompactResult): string {
  switch (result.status) {
    case 'ok':
      return `compacted — ${result.tokensBefore.toLocaleString()} tokens summarised${
        result.autoContinued ? ' (continued)' : ''
      }`
    case 'busy':
      return 'compact: this conversation is already being compacted — try again when it finishes'
    case 'overflow':
      return `compact failed: ${result.message}`
    case 'empty':
      return 'compact: session is too small to summarise — try again after a few more turns'
    case 'error':
      return `compact failed: ${result.message}`
  }
}

function compactResultTone(result: CompactResult): 'info' | 'warn' | 'error' {
  if (result.status === 'ok') return 'info'
  if (result.status === 'error') return 'error'
  return 'warn'
}

interface ChatViewProps {
  conversation: Conversation
  backend: ChatBackend
  modelOptions: ModelOption[]
  catalogLoading?: boolean
  density?: 'route' | 'dock'
  /** The chat's title, the header's label ('Chat' when absent). */
  panelTitle?: string
  /** Close the hosting pane — the header's standard ✕ when present. */
  onRequestClose?: () => void
  /** The pane's command registrar: chat's keys and palette rows. */
  commands?: PageCommandsApi
  /**
   * Drill-out affordance for narrow (one-pane-at-a-time) hosts: when
   * set, the header renders a ← back button returning to the session
   * list and the chrome tightens to the compact (dock) padding.
   */
  onBack?: () => void
  onUpdateModel: (id: string, model: ModelId) => void
  onUpdateThinkingLevel: (id: string, level: ThinkingLevel) => void
  /** Persist the chat's inference speed; absent hides the Speed switch. */
  onUpdateSpeed?: (id: string, speed: SpeedLevel) => void
  onUpdateWorkingDir: (id: string, dir: string | null) => void
  /**
   * Open a new chat in this pane from the given choices and send its text
   * as the first message once it can: how another agent profile is picked
   * in a chat that has started (the text is a summary of this one). Absent,
   * a started chat's profile cannot be changed.
   */
  onStartNewChat?: (draft: NewChatDraft) => void
  onAppendMessage: (id: string, message: Message) => void
  onPatchMessage: (
    id: string,
    messageId: string,
    patch: MessagePatch | ((message: Message) => MessagePatch),
  ) => void
  onCompactConversation: (id: string, marker: Message) => void
  /**
   * Render as a side chat inside another chat's side panel: no page header,
   * no folder or memory controls, a transcript that starts at `since` (the
   * fork copied everything before it) with `empty` shown until it has
   * messages, and a composer that ignores inserts meant for the main chat
   * and takes the caret only when `autoFocus` asks for it.
   */
  side?: {
    since: number
    /** The fork's copy of the entry it was cut at: messages after it are the side chat's. */
    fromEntry?: string | null
    empty: ReactNode
    autoFocus?: boolean
    /** The quote waiting in the composer: sent as a blockquote ahead of the question. */
    quote?: SideChatQuote | null
    onRemoveQuote?: () => void
    onQuoteSent?: (quote: SideChatQuote) => void
    /** Quotes this side chat sent: cards in its transcript, and the way back. */
    quotes?: readonly SideChatQuote[]
    onJumpToQuote?: (quote: SideChatQuote) => void
    /** On a phone: the one-row composer and a one-line quote. */
    compact?: boolean
    /**
     * An engine side chat (chat-projects §2.3.2): the model label with a
     * lock instead of the picker, and sends that name no model or option
     * (the harness runs the side chat on its lock).
     */
    locked?: { label: string; model?: string } | null
    /** The composer's idle placeholder ("Ask aside…"). */
    placeholder?: string
    /** A quiet line above the composer: model, effort and account. */
    metaLine?: string | null
    /** Entry ids of the summary replies, drawn as summary cards. */
    summaries?: readonly string[]
    /** "Bring back" on every reply: the text goes to the conversation's composer. */
    onBringBack?: (text: string) => void
    /** "Bring back", or "Bring back to <title>" on a phone. */
    bringBackLabel?: string
  }
  /** The pane edge the side panel hugs: opposite the conversation list. */
  asideSide?: 'left' | 'right'
  /** False for a chat that opens by itself while somebody writes elsewhere. */
  takesCaret?: boolean
  /** Somebody has written, attached or sent something here. */
  onUsed?: () => void
}

/** The Judge row while no judge worker's picker is registered. */
const JUDGE_SETUP_CONTROL: ComposerControlRegistration = {
  id: 'judge-setup',
  label: 'Decision model',
  render: ({ locked }: ComposerControlProps) => (
    <JudgeSetupPill disabled={locked} />
  ),
}

/** The picker's list while another harness's list is being read. */
const NO_MODELS: ModelOption[] = []
const NO_PROVIDERS: ProviderListEntry[] = []

/**
 * The Stops of each chat so far: a send compares the count before and after
 * it waits, also when the person left the chat and came back meanwhile.
 */
const stops = new Map<string, number>()

/**
 * Queued messages the person is removing, by entry id, until the harness has
 * answered. Not per view: a Stop in another one must not take them back.
 */
const removals = new Map<string, Promise<unknown>>()

/** How long a Stop waits for a queue the console has not read. */
const STOP_READS_QUEUE_MS = 2_000
/** How long it waits for the draft to be saved. */
const STOP_SAVES_DRAFT_MS = 2_000
/** So long what is written during a Stop waits for the harness's answer to it. */
const STOP_ANSWERS_MS = 30_000
/** A save that failed is made again after this long, so many times. */
const SAVE_AGAIN_MS = 500
const SAVE_TRIES = 30
const EDIT_UNSURE =
  'Your edit may have been saved. It is in the composer too: look before you send it.'
const NOTHING_TO_EDIT: readonly { id: string }[] = []
/** What is typed into a queued message is kept once the keys rest for this long. */
const KEEP_EDIT_AFTER_MS = 250

/**
 * The composer clears itself right after it hands a message over. One turned
 * away at once waits for that, or it would be cleared with the draft it is
 * put back into.
 */
const composerCleared = () => Promise.resolve()

/**
 * Messages that came back to the composer, by entry id, so none does twice:
 * a Stop and a failed send can both bring one back, from two views of a chat.
 */
const backInComposer = new Set<string>()

/**
 * What was put back of messages that may have arrived, by entry id. One that
 * did can wait in the queue: a Stop that takes it out brings back what the
 * person has deleted of this copy by then.
 */
const unsureCopies = new Map<
  string,
  QueuedRow & { attachments: Attachment[] }
>()

function rememberUnsure(row: QueuedRow & { attachments?: Attachment[] }): void {
  unsureCopies.set(row.id, {
    id: row.id,
    text: row.text,
    // Deleting a file from the draft deletes what was stored of it.
    attachments: (row.attachments ?? []).map(({ attachmentId, ...a }) =>
      a.file ? a : { ...a, attachmentId },
    ),
  })
}

/**
 * Remount the composers of each chat's open views, also for a draft that a
 * view that is gone put back.
 */
const composerRefills = new Map<string, Set<() => void>>()

/**
 * At once: a key pressed before the composer is replaced would save the old
 * one's text over what was just put back.
 */
function refillComposers(conversationId: string): void {
  flushSync(() => {
    for (const refill of composerRefills.get(conversationId) ?? []) refill()
  })
}

/** Coordinate a conversation's composer, transcript and file navigation using its own workspace. */
export function ChatView({
  conversation,
  backend,
  modelOptions: contextModelOptions,
  catalogLoading: contextCatalogLoading,
  density = 'route',
  panelTitle,
  onRequestClose,
  commands,
  onBack,
  onUpdateModel,
  onUpdateThinkingLevel,
  onUpdateSpeed,
  onUpdateWorkingDir,
  onStartNewChat,
  onAppendMessage,
  onPatchMessage,
  onCompactConversation,
  side,
  asideSide = 'right',
  takesCaret = true,
  onUsed,
}: ChatViewProps) {
  const readOnly = conversation.sessionMetadata?.read_only === true
  // Beside the title in the header: read-only, or a non-default agent.
  const headerAside = readOnly
    ? 'Read-only'
    : conversation.agentProfile &&
        conversation.agentProfile.id !== DEFAULT_AGENT_ID
      ? conversation.agentProfile.name
      : null
  const imported =
    typeof conversation.sessionMetadata?.external_source === 'string'
  const [importedTurnEstablished, setImportedTurnEstablished] = useState<
    boolean | null
  >(backend.id === 'real' ? null : false)
  const [importTurnError, setImportTurnError] = useState<string | null>(null)
  // The profile picked in a started chat, while the new-chat offer is open.
  const [handoffProfile, setHandoffProfile] =
    useState<AgentProfileSnapshot | null>(null)
  const [importCheck, setImportCheck] = useState(0)
  const checkingImportedTurn =
    imported && !readOnly && importedTurnEstablished === null
  const importNeedsSetup =
    imported &&
    importedTurnEstablished === false &&
    (!conversation.model || !conversation.workingDir)
  // An imported history with no ADE turn yet is a fresh session as far as
  // the pickers are concerned: its messages came from elsewhere, so they
  // must not lock the model and agent the reader is being asked to choose.
  const importedAwaitingSetup = imported && importedTurnEstablished === false
  // This chat's composer on the insert bus: its own palette row focuses it,
  // not whichever chat beside it was used last.
  const composerId = useId()
  const viewRef = useRef<HTMLElement>(null)
  const [isStreaming, setIsStreaming] = useState(false)
  // Pre-content phase of this tab's in-flight send, for the thinking
  // waiting indicator detail: submit → harness::send ack → turn-started.
  // Null once content streams (or for turns this tab didn't start).
  const [turnPhase, setTurnPhase] = useState<
    'sending' | 'accepted' | 'merged' | 'started' | null
  >(null)
  const thinkingLevel = conversation.thinkingLevel ?? DEFAULT_THINKING_LEVEL
  const [modelPickerOpenRequest, setModelPickerOpenRequest] = useState<
    number | undefined
  >(undefined)
  const handleOpenModelPicker = useCallback(() => {
    if (readOnly) return
    setModelPickerOpenRequest((current) => (current ?? 0) + 1)
  }, [readOnly])
  /* With no model yet, setup does the whole job — find a signed-in CLI or a
 key on this machine, add the worker, store the key — where the picker
 can only list providers. The picker stays the fallback. */
  const handleConfigureProvider = useCallback(() => {
    if (onboardingWizardAvailable()) requestOnboardingWizard('models')
    else handleOpenModelPicker()
  }, [handleOpenModelPicker])
  /* An agent profile that pins the model locks the model-and-reasoning panel
     (ChatSettingsSheet passes `modelDisabled` to the panel that carries the
 effort control, not only to the model list). */
  const modelLocked = Boolean(conversation.agentProfile?.model)
  // What the person picked in this view; what waits in the queue follows it.
  const [picks, setPicks] = useState(0)
  const handleThinkingLevelChange = useCallback(
    (next: ThinkingLevel) => {
      onUpdateThinkingLevel(conversation.id, next)
      setPicks((count) => count + 1)
    },
    [conversation.id, onUpdateThinkingLevel],
  )
  const speed = conversation.speed ?? DEFAULT_SPEED
  const handleSpeedChange = useMemo(
    () =>
      onUpdateSpeed
        ? (next: SpeedLevel) => {
            onUpdateSpeed(conversation.id, next)
            setPicks((count) => count + 1)
          }
        : undefined,
    [conversation.id, onUpdateSpeed],
  )
  /* Lives on the conversation record, not in local state: the interactive
 picker is on the new-session screen, so a reset on a tab switch (ChatPanel
 keys this view by conversation id) would be invisible. */
  const effectiveSystemPrompt =
    conversation.systemPrompt ?? DEFAULT_SYSTEM_PROMPT_STATE
  const abortRef = useRef<AbortController | null>(null)
  const { functionEntries } = useFunctionsCatalog(backend.id)
  const conversationsCtx = useConversationsCtxOptional()
  const connectionState = conversationsCtx?.connectionState

  // The side panel (Context + Side chat) rides beside a real, writable chat;
  // a side chat itself has none. It shows once the chat has started: before
  // that there is nothing to read or to fork.
  const asideAvailable =
    !side && !readOnly && backend.id === 'real' && conversationsCtx !== null
  const asideEnabled =
    asideAvailable &&
    (conversation.started === true || conversation.messages.length > 0)
  const phoneViewport = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const [asideRequest, setAsideRequest] = useState<AsideRequest | null>(null)
  const [asideSheetOpen, setAsideSheetOpen] = useState(false)
  // The pane in sight (the column or the phone drawer), for the header's
  // button and the context items' refresh rules (chat-projects §1.2.4).
  const [asideVisible, setAsideVisible] = useState(false)
  const realBackend = backend.id === 'real'
  const chatCaps = useChatCapabilities(realBackend)
  // The harness that runs this conversation (chat harnesses M2): its chip,
  // its mark and the controls it takes. A side chat runs on its parent's.
  const harnessUi = chatCaps.harnesses && !side && conversationsCtx !== null
  const harnessCatalog = useHarnessCatalog(harnessUi)
  const harnessId = harnessUi
    ? (conversation.harness ??
      (conversation.draft ? harnessCatalog.default : DEFAULT_HARNESS_ID))
    : DEFAULT_HARNESS_ID
  const harness = harnessEntry(harnessCatalog, harnessId)
  const harnessControls = harnessUi
    ? harness.capabilities
    : ALL_HARNESS_CAPABILITIES
  // Whether a message can join the running turn, or wait for its end: the harness says
  // so for its own loop as well. Without the choice every message does what it did.
  const canJoin =
    chatCaps.sendQueued &&
    (harnessId === DEFAULT_HARNESS_ID || harnessControls.steer)
  const canJoinRef = useRef(canJoin)
  canJoinRef.current = canJoin
  const followUp = useFollowUp()
  // The model list is the harness's (D15): the chat context holds iii's;
  // a conversation on another harness reads its own.
  const ownModelList =
    harnessUi && chatCaps.harnessModels && harnessId !== DEFAULT_HARNESS_ID
  const ownModels = useModelPickerSource(backend.id, ownModelList, {
    harness: harnessId,
    viaHarness: true,
  })
  // Right after a switch the source still holds the earlier agent's list:
  // offering it would send that agent's model to this one. A list never read
  // (null) is not another agent's: the hook's own loading state stands.
  const ownListStale =
    ownModelList &&
    ownModels.listHarness !== null &&
    ownModels.listHarness !== harnessId
  const modelOptions = ownModelList
    ? ownListStale
      ? NO_MODELS
      : ownModels.modelOptions
    : contextModelOptions
  // The harness probe counts as loading too: until it answers there is no
  // list to read, and the picker said "No models" before "Loading…".
  const catalogLoading =
    (ownModelList
      ? ownListStale || ownModels.catalogLoading
      : contextCatalogLoading) ||
    (conversationsCtx?.harnessStatus.loading ?? false)
  // A draft on another harness starts on that harness's model: the last one
  // picked when it is in this list, else the harness's default, else its first.
  const ownStartingModel = useMemo(
    () =>
      ownModelList
        ? harnessStartingModel(
            ownModels.listHarness,
            harnessId,
            loadLastModel(),
            ownModels.catalogKeys,
            preferredStartingModel(
              ownModels.presentProviders,
              new Set(ownModels.catalogKeys),
            ),
          )
        : null,
    [
      ownModelList,
      ownModels.listHarness,
      ownModels.catalogKeys,
      ownModels.presentProviders,
      harnessId,
    ],
  )
  // Discovered sessions (sub-agents, turns other clients sent) carry no
  // client-side model choice: the latest reply's model stands in, and its
  // provider decides the Claude Code surfaces (the chip, the limit card and
  // Details' account row read the same `chatProvider`).
  const effectiveModel = useMemo(
    () => effectiveModelOf(conversation, modelOptions),
    [conversation, modelOptions],
  )
  // A chat on another harness with no model of its own (a switched chat, an
  // imported or discovered one) gets that harness's starting model; a chat
  // whose own agent named one keeps it, so the transcript must be read first.
  const needsStartingModel =
    !side &&
    !readOnly &&
    !conversation.model &&
    (conversation.draft === true ||
      (conversation.hydrated !== false &&
        harnessId !== DEFAULT_HARNESS_ID &&
        !effectiveModel))
  // It comes by itself once the harness's list is read, right after a switch
  // above all: until then a message waits instead of asking for a model.
  const startingModelComing =
    needsStartingModel &&
    ownModelList &&
    (catalogLoading || ownStartingModel !== null)
  useEffect(() => {
    if (!needsStartingModel || !ownStartingModel) return
    conversationsCtx?.setHarness(conversation.id, harnessId, ownStartingModel)
  }, [
    needsStartingModel,
    ownStartingModel,
    conversationsCtx,
    conversation.id,
    harnessId,
  ])
  // Each answer's footer reads "<harness> · <model>" (D7, D13).
  const replyHarness = useMemo<ReplyHarness | null>(
    () =>
      harnessUi
        ? {
            id: harnessId,
            name: harness.name,
            modelOptions,
            catalog: harnessCatalog,
          }
        : null,
    [harnessUi, harnessId, harness.name, modelOptions, harnessCatalog],
  )
  const harnessSendRef = useRef<{ harness?: string; compact: boolean }>({
    compact: true,
  })
  harnessSendRef.current = {
    harness: harnessUi ? harnessId : undefined,
    compact: compactIsCommand(harnessId, harnessControls),
  }
  const chatProjects = useChatProjects(realBackend)
  const chatSettings = useChatSettings(realBackend)
  // The conversation's side chats as this tab's session list has them:
  // their activity re-reads the context items (titles, counts, running).
  const listedConversations = conversationsCtx?.conversations
  const sideChatsHere = useMemo(
    () =>
      asideEnabled && listedConversations
        ? findSideChat(listedConversations, conversation.id)
        : [],
    [asideEnabled, listedConversations, conversation.id],
  )
  const sideTick = sideChatsHere
    .map((c) => `${c.id}:${c.updatedAt}:${c.status ?? ''}:${c.title}`)
    .join('|')
  const contextItems = useContextItems(conversation.id, {
    enabled: asideEnabled && chatCaps.contextItems,
    visible: asideVisible,
    messageTick: `${conversation.messages.length}|${sideTick}`,
  })
  // Side chats from the engine (`harness::side-chat::*`), several per
  // conversation; without them the pane keeps its own one-fork side chat.
  const engineSideChats = asideEnabled && chatCaps.sideChats
  const conversationMetadata = conversation.sessionMetadata
  const dismissedPrKeys = useMemo(
    () =>
      new Set(dismissedPullRequests({ sessionMetadata: conversationMetadata })),
    [conversationMetadata],
  )
  const gathered = contextItems.items
  const { sessionMetadata: linkMetadata } = linkHolder(
    conversation,
    conversationsCtx?.conversations ?? [],
  )
  const contextCount = useMemo(() => {
    if (!gathered) return 0
    const pullRequests = gathered.pull_requests.filter(
      (pr) => !dismissedPrKeys.has(`${pr.repo}#${pr.number}`),
    )
    return (
      contextItemCount(gathered, dismissedPrKeys) +
      linkedExtra(linkedItems({ sessionMetadata: linkMetadata }), {
        pullRequests,
        links: gathered.links,
      })
    )
  }, [gathered, dismissedPrKeys, linkMetadata])
  const [detailsOpen, setDetailsOpen] = useState(false)
  const [detailsSection, setDetailsSection] = useState<
    ConversationDetailsSection | undefined
  >(undefined)
  const openDetails = useCallback((section?: ConversationDetailsSection) => {
    setDetailsSection(section)
    setDetailsOpen(true)
  }, [])
  const chatProject =
    conversation.projectId && conversation.projectId !== NO_PROJECT
      ? (chatProjects.projects.find(
          (project) => project.id === conversation.projectId,
        ) ?? null)
      : null
  // The folder chip's colour: the chat's project, else (a chat with none
  // yet) the project the chosen folder belongs to.
  const composerProjectColor =
    chatProject?.color ??
    (conversation.workingDir
      ? chatProjects.projects.find((project) =>
          project.folders.some(
            (folder) =>
              conversation.workingDir === folder ||
              conversation.workingDir?.startsWith(`${folder}/`),
          ),
        )?.color
      : undefined)
  // Claude Code accounts (chat-projects §4.3): the chip and the limit card,
  // for claude-code conversations on an engine with the whole feature.
  const claudeAccounts = useClaudeAccounts(realBackend)
  // The chip is for wide surfaces only (D138): the ADE wider than 768.
  const wideHeader = useMediaQuery(WIDE_HEADER_QUERY)
  // Putting the pane away is a request the pane carries out itself: it
  // knows whether it is the column (fold it) or the drawer beside a narrow
  // chat (close it). Writing the column's stored state alone left the
  // drawer open.
  const [asideHideSeq, setAsideHideSeq] = useState(0)
  const hideAside = useCallback(() => {
    if (phoneViewport) setAsideSheetOpen(false)
    else setAsideHideSeq((seq) => seq + 1)
  }, [phoneViewport])
  // The name opens Conversation details (§1.3.5).
  const canEditDetails =
    conversationsCtx !== null &&
    !side &&
    !readOnly &&
    conversation.draft !== true
  const showAside = useCallback(
    (tab: AsideTab, quote?: SideChatQuote) =>
      setAsideRequest((current) => ({
        seq: (current?.seq ?? 0) + 1,
        tab,
        ...(quote ? { quote } : {}),
      })),
    [],
  )
  // An observer roll-up in the transcript opens the Observers section.
  const showObservers = useCallback(
    () =>
      setAsideRequest((current) => ({
        seq: (current?.seq ?? 0) + 1,
        tab: 'context',
        section: 'observers',
      })),
    [],
  )
  // The quote waiting in the side chat's composer, and the ones it sent:
  // their source messages stay marked here while the side chat holds them.
  const [pendingQuote, setPendingQuote] = useState<SideChatQuote | null>(null)
  const askInSideChat = useCallback(
    (quote: SideChatQuote) => {
      setPendingQuote(quote)
      showAside('side-chat', quote)
    },
    [showAside],
  )
  // The quotes every side chat of this chat sent (and the one waiting):
  // their source messages stay marked here while a side chat holds them.
  // Keyed on the quotes themselves, so the marks (and every message reading
  // them) stay put while a reply streams.
  const sentQuotesKey = JSON.stringify(
    sideChatsHere.map((c) => c.sessionMetadata?.[SIDE_CHAT_QUOTES_KEY] ?? null),
  )
  // biome-ignore lint/correctness/useExhaustiveDependencies: sentQuotesKey stands for the side chats' quotes
  const sentQuotes = useMemo(
    () => sideChatsHere.flatMap((c) => sideChatQuotes(c)),
    [sentQuotesKey],
  )
  const heldQuotes = useMemo(
    () => (pendingQuote ? [...sentQuotes, pendingQuote] : sentQuotes),
    [sentQuotes, pendingQuote],
  )
  // Engine side chats (chat-projects §2.3.1): "Side chat" on a reply forks
  // at it, and the mark under each forked message opens its side chat.
  const forkSideChat = useCallback(
    (entryId: string) =>
      setAsideRequest((current) => ({
        seq: (current?.seq ?? 0) + 1,
        tab: 'side-chat',
        fork: { entryId },
      })),
    [],
  )
  const openSideChat = useCallback(
    (id: string) =>
      setAsideRequest((current) => ({
        seq: (current?.seq ?? 0) + 1,
        tab: 'side-chat',
        openId: id,
      })),
    [],
  )
  const markPairs: [string, SideChatMark[]][] = []
  if (engineSideChats) {
    const rows = sideChatRows(
      contextItems.items?.side_chats,
      conversationsCtx?.conversations ?? [],
      conversation.id,
    ).sort((a, b) => a.createdAt - b.createdAt)
    const byMessage = new Map<string, SideChatMark[]>()
    for (const row of rows) {
      const entryId = row.fromEntryId
      if (!entryId) continue
      // The last row the entry rendered: a reply split around its calls
      // carries the mark under its end.
      let target: string | null = null
      for (const message of conversation.messages) {
        if (belongsToEntry(message.id, entryId)) target = message.id
      }
      if (!target) continue
      byMessage.set(target, [
        ...(byMessage.get(target) ?? []),
        { id: row.id, title: row.title },
      ])
    }
    markPairs.push(...byMessage)
  }
  const markKey = JSON.stringify(markPairs)
  const sideChatMarks = useMemo(
    () => new Map<string, SideChatMark[]>(JSON.parse(markKey)),
    [markKey],
  )
  const sideChatValue = useMemo(
    () =>
      asideEnabled
        ? {
            ask: askInSideChat,
            quotedIds: new Set(heldQuotes.map((quote) => quote.messageId)),
            ...(engineSideChats
              ? {
                  fork: forkSideChat,
                  marks: sideChatMarks,
                  open: openSideChat,
                }
              : {}),
          }
        : null,
    [
      asideEnabled,
      askInSideChat,
      heldQuotes,
      engineSideChats,
      forkSideChat,
      sideChatMarks,
      openSideChat,
    ],
  )
  // A quote card's way back: land this transcript on its source message.
  const [quoteFocusId, setQuoteFocusId] = useState<string | null>(null)
  const sideQuotesValue = useMemo(
    () =>
      side
        ? {
            quotes: side.quotes ?? [],
            jump: (quote: SideChatQuote) => side.onJumpToQuote?.(quote),
          }
        : null,
    [side],
  )
  // An engine side chat's replies: summary cards and "Bring back".
  const sideSummariesKey = (side?.summaries ?? []).join('\n')
  const onBringBack = side?.onBringBack
  const bringBackLabel = side?.bringBackLabel ?? 'Bring back'
  const sideRepliesValue = useMemo(
    () =>
      onBringBack
        ? {
            summaries: new Set(
              sideSummariesKey ? sideSummariesKey.split('\n') : [],
            ),
            bringBack: onBringBack,
            bringBackLabel,
          }
        : null,
    [onBringBack, sideSummariesKey, bringBackLabel],
  )
  const sideSince = side?.since
  const sideFrom = side?.fromEntry
  const shownMessages = useMemo(
    () =>
      sideSince === undefined
        ? conversation.messages
        : sideChatMessages(conversation.messages, sideSince, sideFrom),
    [conversation.messages, sideSince, sideFrom],
  )
  const workingDirEnabled =
    !readOnly &&
    backend.id === 'real' &&
    (conversationsCtx ? conversationsCtx.shellAvailable : false)
  // Until the shell probe answers, the composer holds the folder chip's
  // place (disabled), so the chip arriving does not push the input down.
  const workingDirPending =
    !readOnly &&
    backend.id === 'real' &&
    !workingDirEnabled &&
    (conversationsCtx?.shellLoading ?? false)
  const workingDirRef = useRef(conversation.workingDir ?? null)
  workingDirRef.current = conversation.workingDir ?? null
  // Files in the composer's `@` / `#` menus come from the shell worker's
  // quick-open search under the session's folder; without shell there is
  // no folder and no search.
  const conversationWorkingDir = conversation.workingDir ?? null
  const searchFiles = useMemo(
    () =>
      workingDirEnabled && conversationWorkingDir
        ? createWorkspaceFileSearch(conversationWorkingDir)
        : undefined,
    [workingDirEnabled, conversationWorkingDir],
  )
  // Worker mention searches (`@kanban:…`) learn which chat and folder they
  // were asked from; a provider may rank by it or leave the asking session out.
  const mentionContext = useMemo(
    () => ({
      session_id: conversation.id,
      ...(conversationWorkingDir
        ? { working_dir: conversationWorkingDir }
        : {}),
    }),
    [conversation.id, conversationWorkingDir],
  )
  // A worker that joins (or leaves) brings (or takes) its `@name` with it.
  useMentionProviderRefresh(backend.id === 'real')
  // A clicked file pill opens the shell explorer on that file — on the
  // referenced lines when the mention carries a window. Relative mentions
  // resolve against the session's folder; absolute ones (a file referenced
  // from a shell rooted elsewhere) go as they are.
  const [fileOpenError, setFileOpenError] = useState<string | null>(null)
  const handleOpenFileMention = useCallback(
    (ref: FileMentionRef) => {
      if (!workingDirEnabled || ref.path.endsWith('/')) return
      setFileOpenError(null)
      try {
        openChatFile(ref, workingDirRef.current)
      } catch (error) {
        setFileOpenError(
          error instanceof Error ? error.message : 'Could not open this file.',
        )
      }
    },
    [workingDirEnabled],
  )
  const workingDirActivationRef = useRef<{
    path: string
    token: symbol
    promise: Promise<string | null | undefined>
  } | null>(null)
  const [workingDirResolving, setWorkingDirResolving] = useState(false)
  // Counts what a send that waits must not outlast: the folder being gone, and
  // a Stop.
  const [heldSendDrops, setHeldSendDrops] = useState(0)
  const harnessBlocked = conversationsCtx
    ? isChatBlockedByHarness(conversationsCtx.harnessStatus)
    : false
  // The session list can render a server session before its transcript read
  // finishes. Until then, an empty local message list says nothing about
  // whether this is the first turn, so defer the whole request.
  const sessionHydrating = isSessionSubmitBlockedByHydration({
    realBackend: backend.id === 'real',
    draft: conversation.draft,
    hydrated: conversation.hydrated,
  })
  const executionBlocked =
    readOnly || harnessBlocked || sessionHydrating || workingDirResolving
  const submitBlocked =
    executionBlocked || checkingImportedTurn || importNeedsSetup
  const submitBlockedRef = useRef(executionBlocked)
  submitBlockedRef.current = executionBlocked
  // biome-ignore lint/correctness/useExhaustiveDependencies: session status changes announce newly established turns; importCheck re-runs the check on Retry.
  useEffect(() => {
    if (
      !imported ||
      readOnly ||
      backend.id !== 'real' ||
      harnessBlocked ||
      (connectionState !== undefined && connectionState !== 'connected')
    )
      return
    let current = true
    void getIiiClient()
      .then((client) => getTurnStatus(client, conversation.id))
      .then((status) => {
        if (!current) return
        setImportedTurnEstablished(Boolean(status?.turn_id))
        setImportTurnError(null)
      })
      .catch((error) => {
        if (current) setImportTurnError(errText(error))
      })
    return () => {
      current = false
    }
  }, [
    imported,
    readOnly,
    backend.id,
    harnessBlocked,
    conversation.id,
    conversation.status,
    connectionState,
    importCheck,
  ])
  // This view is keyed by conversation, so mounting IS opening a session:
  // the caret belongs in the composer, on the devices where that is free.
  const focusComposerOnOpen = useMediaQuery(DESKTOP_POINTER_QUERY) && takesCaret

  /* What the model on the other end can do with a picture, read at send time
 rather than closed over: the send and edit-queued callbacks are built
 before the catalog lookup below, and a model switched between typing and
 sending has to be the one the guard judges. Filled in further down. */
  const visionRef = useRef<{ supports?: boolean; model: string | null }>({
    supports: undefined,
    model: null,
  })

  // Live view of the transcript for the long-running stream loop: the
  // session-events reconciler (use-conversations) may add/replace rows while
  // a turn is in flight, and dedupe-by-functionCallId must see them.
  const messagesRef = useRef(conversation.messages)
  messagesRef.current = conversation.messages

  // The background shells and monitors the conversation's harness reports
  // (chat harnesses H26; Claude Code's, on `claude-code`): the tray above the
  // composer, the chip on the call that started a shell, the live card under
  // a Monitor call. Only for a harness whose row declares
  // `capabilities.background` on an engine with its four
  // `<harness>::background::*` functions. A store outside React's tree: this
  // view holds it and never redraws on a notice; the tray, each chip and each
  // card read their own slice.
  const backgroundStore = useBackgroundStore({
    sessionId: conversation.id,
    harness:
      realBackend && harnessUi && conversation.draft !== true
        ? backgroundHarness(harness, chatCaps.backgroundHarnesses)
        : null,
    // A sub-agent's transcript (its harness is the agent's, `metadata.agent`):
    // the harness answers for its own items and tags their notices with it.
    transcript: conversation.parentId !== undefined,
  })
  // Driver-owned session status from session-manager (status-changed events);
  // covers reloads and turns observed from another tab. Local isStreaming
  // covers the gap before the first status event lands.
  const serverWorking = conversation.status === 'working'
  // A stop is honoured on the spot: the moment the reader asks, the turn
  // reads as over here — composer back to Send, waiting indicator gone —
  // while the harness winds the real turn down (a running call can take it
  // a while). The override lifts once the server reports idle, or when the
  // stop RPC itself fails and the turn is genuinely still running.
  const [stopRequested, setStopRequested] = useState(false)
  // A Stop of this chat, from any view, is still going out: an Enter waits in
  // the composer until it has.
  const stopGoingOut = useSyncExternalStore(
    onStopGoingOut,
    () => isStopGoingOut(conversation.id),
    () => false,
  )
  useEffect(() => {
    if (!serverWorking && !isStreaming) setStopRequested(false)
  }, [serverWorking, isStreaming])
  // biome-ignore lint/correctness/useExhaustiveDependencies: a stop belongs to one conversation; switching drops it.
  useEffect(() => {
    setStopRequested(false)
  }, [conversation.id])
  const streamingIndicator = (isStreaming || serverWorking) && !stopRequested
  const [steered, onSteered, onSteeredLost] = useSteerMarks(conversation.id)
  const steerMarks = useOncePerRun(conversation.messages, steered)

  // The ACP agent's mode and other options in this chat, kept by acp-client.
  // `harnessUi` is never true in a side chat, which runs on its parent's.
  const agentOptions = useAgentOptions({
    sessionId: conversation.id,
    harness:
      realBackend && harnessUi && chatCaps.optionHarnesses.includes(harnessId)
        ? harnessId
        : null,
    running: streamingIndicator,
    ready: harness.state === 'ready',
  })

  // Stop requested but not yet finalized server-side. Disables the stop button
  // until status-changed flips the indicator off. The ref is the dedupe guard:
  // synchronous (two clicks in one frame can't both pass, unlike closure
  // state) and readable outside a state updater (React forbids side effects
  // inside updaters — Strict Mode double-invokes them).
  const [stopping, setStopping] = useState(false)
  const stopRequestedRef = useRef(false)
  // Sibling latch for the queue-drain flag: unlike stopRequestedRef it is
  // NEVER reset by the abortRun-failure retry path or the indicator effect —
  // only by the next stream this tab opens. A stream that saw ANY stop
  // attempt must not claim its leftovers are `delivering…` (a cancelled
  // turn's queue lands in the transcript unreacted).
  const stopSeenRef = useRef(false)
  // biome-ignore lint/correctness/useExhaustiveDependencies: a Stop that is over resets both, too.
  useEffect(() => {
    if (!streamingIndicator) {
      stopRequestedRef.current = false
      setStopping(false)
    }
    // Also when only the request is over: a second Stop changes nothing the
    // indicator shows, and would leave the next turn without one.
  }, [streamingIndicator, stopRequested])

  // Messages queued mid-stream (MOT-3837): shown at the end of the chat until the
  // harness drains them into the transcript. Each draft carries the predicted
  // entry id of its eventual transcript row.
  const [queuedDrafts, setQueuedDrafts] = useState<UserMessage[]>([])
  // Queue rows read `delivering…` instead of `queued` while this is set —
  // see the drain-window block below `queuedStrip` for who sets/clears it.
  const [drainingQueue, setDrainingQueue] = useState(false)

  // Drafts belong to one conversation; never leak across switches. The
  // drain flag rides along — it describes the previous conversation's turn.
  // biome-ignore lint/correctness/useExhaustiveDependencies: reset on id change only
  useEffect(() => {
    setQueuedDrafts([])
    setDrainingQueue(false)
  }, [conversation.id])

  // Pop a draft into the chat the moment its drained row (same predicted
  // entry id) arrives via session events — the transcript owns it from there.
  useEffect(() => {
    if (queuedDrafts.length === 0) return
    const ids = new Set(conversation.messages.map((m) => m.id))
    setQueuedDrafts((drafts) => {
      const next = drafts.filter((d) => !ids.has(d.id))
      return next.length === drafts.length ? drafts : next
    })
  }, [conversation.messages, queuedDrafts.length])

  // Drafts this tab has handed to the harness but not heard back about: they
  // are not browsable yet (an edit would race the enqueue), so they stay
  // out of the composer's ↑ list until `queueMessage` answers.
  const [pendingQueueIds, setPendingQueueIds] = useState<ReadonlySet<string>>(
    () => new Set(),
  )
  // The queued message the composer is editing (`null` = a live draft). It
  // was taken back out of the harness's queue when browsing began, so the
  // composer is the only copy; the strip hides its row meanwhile.
  const [browsedQueuedId, setBrowsedQueuedId] = useState<string | null>(null)
  // Bumped to remount the composer so it picks up a draft written for it.
  // The Composer clears itself as soon as it hands a payload over, but an imported session is
  // only checked after that: a send it turns away goes back into the draft, and the Composer
  // remounts to pick the text and chips up again.
  const [composerGeneration, setComposerGeneration] = useState(0)
  const composerGenerationRef = useRef(composerGeneration)
  composerGenerationRef.current = composerGeneration
  // The composer a returned message came back in takes the caret from the one
  // it replaces, and otherwise as a chat that opens does, but never from
  // somebody who is elsewhere by then.
  const [refilled, setRefilled] = useState({
    generation: 0,
    caret: 'free' as 'box' | 'free' | 'elsewhere',
  })
  useEffect(() => {
    const refill = () => {
      const { activeElement: at, body } = document
      const shell = at?.closest('.composer-shell')
      const free =
        !at || at === body || viewRef.current?.contains(shell ?? null)
      setRefilled({
        generation: composerGenerationRef.current + 1,
        caret: !free
          ? 'elsewhere'
          : at?.closest('.composer-editor')
            ? 'box'
            : 'free',
      })
      setComposerGeneration((generation) => generation + 1)
    }
    const refills = composerRefills.get(conversation.id) ?? new Set()
    composerRefills.set(conversation.id, refills.add(refill))
    const off = onDraftReplaced(conversation.id, refill)
    return () => {
      off()
      refills.delete(refill)
      if (refills.size === 0) composerRefills.delete(conversation.id)
    }
  }, [conversation.id])
  // Answers waiting until the chat can send (`Composer`). One that still
  // waits when the chat closes stays in its draft.
  const heldSendsRef = useRef<string[]>([])
  const draftsRef = useRef(conversationsCtx)
  draftsRef.current = conversationsCtx
  useEffect(
    () => () => {
      const held = heldSendsRef.current.splice(0)
      if (held.length === 0) return
      const typed = draftsRef.current?.getDraftText(conversation.id)?.trim()
      draftsRef.current?.setDraftText(
        conversation.id,
        [...(typed ? [typed] : []), ...held].join('\n\n'),
      )
      // Another view of the chat shows it too, or its next letter would save
      // over it. One that opens in this same moment is there a turn later.
      queueMicrotask(() => {
        for (const refill of composerRefills.get(conversation.id) ?? []) {
          refill()
        }
      })
    },
    [conversation.id],
  )
  const queuedDraftsRef = useRef(queuedDrafts)
  queuedDraftsRef.current = queuedDrafts
  // The send path is defined further down (it needs the turn machinery);
  // queued edits reach it through this ref.
  // The order the person last arranged (drag, arrows), by id; rows it
  // does not name keep their place after the ones it does. Until the queue is read again.
  const [queueOrder, setQueueOrder] = useState<readonly string[]>([])
  /** Moves the harness has not answered: what is read meanwhile may be from before. */
  const movesRef = useRef(0)
  /** What stood behind a message that was taken out for its edit. */
  const placesRef = useRef(new Map<string, readonly string[]>())
  /** The whole queue in the order it is shown in, by id. */
  const stripOrderRef = useRef<readonly string[]>([])
  const sendQueuedEditRef = useRef<
    (payload: QueuedEditPayload, reason: KeptReason, id: string) => void
  >(() => {})
  const caret =
    composerGeneration > 0 && refilled.generation === composerGeneration
      ? refilled.caret
      : 'free'
  // Messages that were not sent, back in the chat's draft with their files,
  // ahead of what is there by now.
  const putBack = useCallback(
    (
      conversationId: string,
      rows: readonly (QueuedRow & { attachments?: Attachment[] })[],
    ) => {
      if (!conversationsCtx) return
      const { getDraftText, getDraftAttachments } = conversationsCtx
      const files = filesWithPulledBack(
        getDraftAttachments(conversationId),
        rows,
        getDraftText(conversationId),
      )
      conversationsCtx.setDraftText(
        conversationId,
        draftWithPulledBack(getDraftText(conversationId), rows),
      )
      if (files.length > 0) {
        conversationsCtx.setDraftAttachments(conversationId, files)
      }
    },
    [conversationsCtx],
  )
  const keepQueuedAsDraft = useCallback(
    (
      conversationId: string,
      payload: QueuedEditPayload,
      reason: KeptReason,
    ) => {
      if (!conversationsCtx) return
      putBack(conversationId, [{ id: 'queued-edit', ...payload }])
      refillComposers(conversationId)
      onAppendMessage(
        conversationId,
        reason === 'unsure'
          ? makeSystemNotice(EDIT_UNSURE, 'warn')
          : makeSystemNotice(
              reason === 'edit'
                ? 'Your edit was not sent. It is back in the composer.'
                : pulledBackNotice(1),
            ),
      )
    },
    [conversationsCtx, putBack, onAppendMessage],
  )
  const stopAndHold = chatCaps.stopAndHold ? backend.stopAndHold : undefined
  // What lets waiting messages go comes after a pick that is still on its way to them.
  const repickSettledRef = useRef<() => Promise<void> | null>(() => null)
  const resumeQueued = useMemo(() => {
    const { resumeQueued } = backend
    return (
      resumeQueued &&
      (async (id: string) => {
        await repickSettledRef.current()
        return resumeQueued(id)
      })
    )
  }, [backend])
  const resumeTurn = useMemo(() => {
    const { resumeTurn } = backend
    return (
      resumeTurn &&
      (async (id: string, options: ResumeOptions) => {
        await repickSettledRef.current()
        await resumeTurn(id, options)
      })
    )
  }, [backend])
  // Which way the last Stop went: the harness can come and go since.
  const [stopHolds, setStopHolds] = useState(false)
  const heldQueue = useHeldQueue({
    conversationId: conversation.id,
    running: streamingIndicator,
    stopping: stopRequested && !stopHolds && (isStreaming || serverWorking),
    holding: stopGoingOut && stopHolds,
    pending: pendingQueueIds,
    readable: !!backend.listQueued && !conversation.draft && !readOnly,
    resumeQueued,
    removeQueued: backend.removeQueued,
    warn: (text) =>
      onAppendMessage(conversation.id, makeSystemNotice(text, 'warn')),
  })
  /* The speed a send names: only for a model that advertises speed tiers
 (anything else keeps today's request byte-for-byte), and then always,
 standard included, so switching back from Fast takes effect on the next
 turn instead of the harness carrying the last turn's choice forward. */
  const sendSpeed = useMemo(() => {
    const match = modelOptions.find((o) => o.id === effectiveModel)
    return speedOptionsFor(match).length > 0
      ? effectiveSpeed(match, speed)
      : undefined
  }, [modelOptions, effectiveModel, speed])
  const picked = useMemo(
    () =>
      // A side chat is locked to its conversation's model.
      side || !effectiveModel
        ? {}
        : { model: effectiveModel, thinkingLevel, speed: sendSpeed },
    [side, effectiveModel, thinkingLevel, sendSpeed],
  )
  const resume = useResume({
    conversationId: conversation.id,
    idle:
      chatCaps.resume &&
      !streamingIndicator &&
      !stopRequested &&
      !stopGoingOut &&
      !conversation.draft &&
      !readOnly,
    held: heldQueue.held.size,
    revision: conversation.updatedAt,
    resumeState: backend.resumeState,
    onResumeChanged: backend.onResumeChanged,
    resumeTurn,
    picked,
    releasing: heldQueue.releasing,
  })
  const queuedStripRef = useRef<ReturnType<typeof queuedStripRows>>([])
  // The waiting `/clear`s this page has seen: one can have run by the time a
  // message that stood before it is sent anew.
  const clearRowsRef = useRef(new Set<string>())
  const {
    rows: serverQueued,
    setRows: setServerQueued,
    drop: dropQueued,
  } = heldQueue
  // Only where the harness can change what waits; elsewhere a message keeps what it was
  // sent with. The model is named for the agent the chat runs in, never for another.
  const sentHarness = harnessUi ? harnessId : undefined
  const repickQueued = useMemo(() => {
    const { repickQueued } = backend
    if (!repickQueued || !chatCaps.repickQueued || side || readOnly) return
    return (id: string, picked: PickedModel) =>
      repickQueued(id, {
        ...picked,
        ...(sentHarness ? { harness: sentHarness } : {}),
      })
  }, [backend, chatCaps.repickQueued, side, readOnly, sentHarness])
  const { onItsWay: pickOnItsWay, settled: repickSettled } = useRepickQueued({
    conversationId: conversation.id,
    harnessId,
    picked,
    picks,
    rows: serverQueued,
    setRows: setServerQueued,
    pending: pendingQueueIds,
    repickQueued,
    warn: (text) =>
      onAppendMessage(conversation.id, makeSystemNotice(text, 'warn')),
  })
  repickSettledRef.current = repickSettled
  const picksForQueued =
    repickQueued !== undefined && serverQueued.some((row) => row.follows)
  const serverQueuedRef = useRef(serverQueued)
  serverQueuedRef.current = serverQueued
  // Messages that wait for the end of the turn. One leaves the queue before an edit of
  // it can be sent anew, so they are remembered.
  const afterTurnRef = useRef(new Set<string>())
  for (const row of serverQueued) {
    if (row.afterTurn) afterTurnRef.current.add(row.id)
    else afterTurnRef.current.delete(row.id)
  }
  const storedOriginal = useCallback((id: string) => {
    const row = serverQueuedRef.current.find((r) => r.id === id && r.plain)
    return row && { text: row.text, attachments: [] }
  }, [])
  // Without a turn, a message that waits for the end of one waits for an open
  // question. Sent as a new one it would answer that, so it is edited in its
  // place, and one that was taken out before goes to the draft.
  const idleRef = useRef(true)
  idleRef.current = !isStreaming && !serverWorking
  // How a queued message is changed right now, for a page that comes back after a
  // reload: only the editor has it.
  // A message can be open in another tab as well.
  const [editorId] = useState(lastingTab)
  const backendHold = chatCaps.holdQueued ? backend.holdQueued : undefined
  const holdQueued = useMemo(
    () =>
      backendHold &&
      ((from: string, id: string, held: boolean) =>
        backendHold(from, id, held, editorId)),
    [backendHold, editorId],
  )
  /** Whether the draft is saved, files and all. */
  const saveDraftWhole = useCallback(
    async (id: string, onWords?: () => void) =>
      (await conversationsCtx?.saveDraftNow(id, undefined, onWords)) !== false,
    [conversationsCtx],
  )
  const keepingEditRef = useRef<{ id: string; timer: number } | null>(null)
  const forgetQueuedEdit = useCallback((id: string) => {
    if (keepingEditRef.current?.id === id) {
      window.clearTimeout(keepingEditRef.current.timer)
      keepingEditRef.current = null
    }
    forgetEdit(id)
  }, [])
  const keepQueuedEdit = useCallback(
    (id: string, edit: QueuedEditPayload) => {
      window.clearTimeout(keepingEditRef.current?.timer)
      const kept = { ...edit, editor: editorId }
      noteEdit(conversation.id, id, kept)
      const timer = window.setTimeout(() => {
        const row = queuedDraftsRef.current.find((d) => d.id === id)
        const original = row
          ? { text: row.content, files: row.attachments ?? [] }
          : { text: storedOriginal(id)?.text, files: [] }
        const changed =
          edit.text.trim() !== original.text?.trim() ||
          edit.attachments.map((a) => a.id).join() !==
            original.files.map((a) => a.id).join()
        if (changed) keepEdit(conversation.id, id, kept)
        else forgetEdit(id)
      }, KEEP_EDIT_AFTER_MS)
      keepingEditRef.current = { id, timer }
    },
    [conversation.id, storedOriginal, editorId],
  )
  const queuedEdits = useQueuedEdits({
    conversationId: conversation.id,
    isPaused: useCallback(
      (id: string) => {
        const row = serverQueuedRef.current.find((r) => r.id === id)
        // Held for an edit, it can't go out in the middle of that: not when the
        // limit is over, and not when the question is answered.
        // One that is open somewhere else as well goes on once both are done.
        if (holdQueued) {
          return heldQueue.isHeld(id) && !row?.forLimit && !row?.forEdit
        }
        return (
          heldQueue.isHeld(id) || (idleRef.current && row?.afterTurn === true)
        )
      },
      [holdQueued, heldQueue.isHeld],
    ),
    holdQueued,
    editPaused: useCallback(
      (conversationId: string, id: string, payload: QueuedEditPayload) => {
        const draft = queuedDraftsRef.current.find((d) => d.id === id)
        const stored = storedOriginal(id)
        const original = draft ?? (stored && { content: stored.text })
        if (
          !backend.editQueued ||
          !original ||
          !editsInPlace(original, payload)
        )
          return undefined
        return backend
          .editQueued(conversationId, id, payload.text)
          .then((there) => {
            if (there) {
              setQueuedDrafts((drafts) =>
                drafts.map((d) =>
                  d.id === id ? { ...d, content: payload.text } : d,
                ),
              )
              setServerQueued((rows) =>
                rows.map((r) =>
                  r.id === id ? { ...r, text: payload.text } : r,
                ),
              )
            }
            return there
          })
      },
      [backend, setServerQueued, storedOriginal],
    ),
    removeQueued: useMemo(
      () =>
        heldQueue.takeOut &&
        ((from: string, id: string) => {
          const order = stripOrderRef.current
          const at = order.indexOf(id)
          if (at >= 0) placesRef.current.set(id, order.slice(at + 1))
          return heldQueue.takeOut?.(from, id) ?? Promise.resolve(false)
        }),
      [heldQueue.takeOut],
    ),
    listQueued: backend.listQueued,
    storedOriginal,
    queuedDraftsRef,
    setQueuedDrafts,
    send: useCallback(
      (payload: QueuedEditPayload, reason: KeptReason, id: string) =>
        sendQueuedEditRef.current(payload, reason, id),
      [],
    ),
    canSend: useCallback(
      (id: string) =>
        !submitBlockedRef.current &&
        !isStopGoingOut(conversation.id) &&
        !(idleRef.current && afterTurnRef.current.has(id)),
      [conversation.id],
    ),
    keepAsDraft: useCallback(
      (
        conversationId: string,
        payload: QueuedEditPayload,
        reason: KeptReason,
        id: string,
      ) => {
        keepQueuedAsDraft(conversationId, payload, reason)
        const why = reason === 'unsure' ? 'unsure' : 'edit'
        editWentToDraft(conversationId, id, payload, why, (onWords) =>
          saveDraftWhole(conversationId, onWords),
        )
      },
      [keepQueuedAsDraft, saveDraftWhole],
    ),
    onSettled: forgetQueuedEdit,
    warn: useCallback(
      (conversationId: string, text: string) =>
        onAppendMessage(conversationId, makeSystemNotice(text, 'warn')),
      [onAppendMessage],
    ),
  })
  const heldQueued = queuedEdits.held
  // Rows taken out by the strip's Remove, hidden while the harness answers.
  const [removingQueued, setRemovingQueued] = useState<ReadonlySet<string>>(
    () => new Set(),
  )

  // Safety flush: the turn ended (the harness's finalize drain already
  // appended any leftovers server-side), so surviving drafts become
  // optimistic transcript rows that reconcile in place when events land.
  // A message the composer holds (being edited, or its edit settling) never
  // drained, also when it was taken out of the queue for that: its row stays
  // until the edit settles, and it is not shown as sent. A draft whose `queueMessage` has
  // not answered yet waits too: a rejected enqueue removes it, an accepted
  // one flushes here once the answer lands. So does one being removed, and
  // one the harness holds stays (`useHeldQueue`). One that was held and is gone may
  // have been taken out on another device: it leaves without a row, and the
  // transcript brings it if it did go out.
  const wasHeld = heldQueue.wasHeld
  useEffect(() => {
    if (!heldQueue.settled) return
    const leaving = queuedDrafts.filter(
      (d) =>
        !heldQueued.has(d.id) &&
        !pendingQueueIds.has(d.id) &&
        !removingQueued.has(d.id) &&
        !serverQueued.some((row) => row.id === d.id),
    )
    if (leaving.length === 0) return
    const flushed = new Set(leaving.map((d) => d.id))
    setQueuedDrafts((drafts) => drafts.filter((d) => !flushed.has(d.id)))
    for (const draft of leaving) {
      if (!wasHeld(draft.id)) onAppendMessage(conversation.id, draft)
    }
  }, [
    heldQueue.settled,
    serverQueued,
    queuedDrafts,
    heldQueued,
    pendingQueueIds,
    removingQueued,
    wasHeld,
    conversation.id,
    onAppendMessage,
  ])

  // Server-side queue: while a step streams, `harness::on-message-queued`
  // events signal that another tab or a subagent/observer notification parked
  // a row — refetch `harness::status` → `queued` so the strip shows them, not
  // just this tab's drafts. One catch-up fetch on stream start covers rows
  // queued before the observer was active, and one after a reconnect
  // (`onQueuedMessage`) those of the outage; a fetch that fails is made
  // again. An idle chat reads it for what is held, and keeps only that
  // (the transcript owns everything else by then).
  // Whether `serverQueued` is what the last fetch found: not while one is
  // out, nor after one that failed. A Stop then asks for itself.
  const queueKnownRef = useRef(true)
  useEffect(() => {
    if (connectionState !== undefined && connectionState !== 'connected') {
      queueKnownRef.current = false
    }
  }, [connectionState])
  useEffect(() => {
    const listQueued = backend.listQueued
    if (!heldQueue.reads || !listQueued) return
    // Only the newest fetch counts: one from before an outage may answer
    // late, or never.
    let newest = 0
    let failures = 0
    let retry: ReturnType<typeof setTimeout> | undefined
    // The conversation id IS the engine session_id (see `sessionId` below).
    const refresh = () => {
      clearTimeout(retry)
      const mine = ++newest
      queueKnownRef.current = false
      listQueued(conversation.id, (steered) => {
        if (mine === newest) onSteered(steered)
      }).then(
        (rows) => {
          if (mine !== newest) return
          failures = 0
          queueKnownRef.current = true
          heldQueue.onRead(rows)
          if (movesRef.current === 0) {
            setQueueOrder((order) =>
              orderAfterMove(order, rows, stripOrderRef.current),
            )
          }
        },
        () => {
          if (mine !== newest) return
          if (heldQueue.givesUp(failures + 1)) {
            failures = 0
            onSteeredLost()
            return
          }
          retry = setTimeout(refresh, Math.min(1_000 * 2 ** failures, 30_000))
          failures += 1
        },
      )
    }
    refresh()
    const off = backend.onQueuedMessage?.(conversation.id, () => {
      if (!streamingIndicator) failures = 0
      refresh()
    })
    return () => {
      newest += 1
      clearTimeout(retry)
      off?.()
    }
  }, [
    streamingIndicator,
    heldQueue.reads,
    heldQueue.onRead,
    heldQueue.givesUp,
    onSteered,
    onSteeredLost,
    backend.listQueued,
    backend.onQueuedMessage,
    conversation.id,
  ])

  // The observers this session's agent created (the harness's durable rows,
  // owned by this session): listed in the side panel, removable, detail on
  // click. Pushed — `harness::on-observers-changed` rings on every observer
  // mutation (any tab, fires, expiry, GC) and the handler refetches the list.
  const [sessionObservers, setSessionObservers] = useState<
    SessionObserverInfo[]
  >([])
  const [observersSnapshotSessionId, setObserversSnapshotSessionId] = useState<
    string | null
  >(null)
  // Every full row this tab has EVER fetched, by observer id. When a once
  // observer fires and retires, the refetch drops it — this cache lets the
  // fired ghost keep its full args/filters/conditions after retirement.
  const seenObserversRef = useRef<Map<string, SessionObserverInfo>>(new Map())
  // The current conversation's serialized list loader. Doorbells arrive
  // at-least-once and burst on rapid fires; serialRefresh coalesces them
  // behind one in-flight read so snapshots never apply out of order.
  const observersLoaderRef = useRef<SessionObserverLoader | null>(null)
  const refreshObservers = useCallback(() => {
    observersLoaderRef.current?.refresh()
  }, [])
  useEffect(() => {
    seenObserversRef.current = new Map()
    setSessionObservers([])
    setObserversSnapshotSessionId(null)
    const listObservers = backend.listObservers
    if (!listObservers) return
    const loader = startSessionObserverLoader({
      sessionId: conversation.id,
      listObservers,
      onObserversChanged: backend.onObserversChanged,
      onSnapshot: (rows) => {
        for (const row of rows) seenObserversRef.current.set(row.id, row)
        setSessionObservers(rows)
        setObserversSnapshotSessionId(conversation.id)
      },
    })
    observersLoaderRef.current = loader
    // Catch-up for doorbells missed while hidden (throttled tab). Missed
    // doorbells across a socket outage are reseeded by the backend's
    // reconnect listener.
    const onVisible = () => {
      if (document.visibilityState === 'visible') loader.refresh()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      document.removeEventListener('visibilitychange', onVisible)
      // Discard any in-flight snapshot so the old conversation's rows can't
      // land in the next conversation's state.
      loader.dispose()
      if (observersLoaderRef.current === loader)
        observersLoaderRef.current = null
    }
  }, [backend.listObservers, backend.onObserversChanged, conversation.id])

  const handleDisposeObserver = useCallback(
    async (observerId: string) => {
      try {
        await backend.disposeObserver?.(observerId, conversation.id)
        setSessionObservers((rows) => rows.filter((t) => t.id !== observerId))
      } catch (err) {
        onAppendMessage(
          conversation.id,
          makeSystemNotice(
            `could not remove the observer — ${err instanceof Error ? err.message : String(err)}`,
            'error',
          ),
        )
      }
      refreshObservers()
    },
    [backend, conversation.id, onAppendMessage, refreshObservers],
  )

  // Fired-observer history: durable `observer_fired` transcript entries (mapped
  // to system messages). Drives the panel's fired/removed ghost rows so a once
  // observer stays visible after the harness drops it from the list.
  const firedObservers = useMemo<ObserverFiredData[]>(() => {
    const out: ObserverFiredData[] = []
    for (const m of conversation.messages) {
      if (m.role === 'system' && m.kind === 'observer-fired' && m.observer) {
        out.push(m.observer)
      }
    }
    return out
  }, [conversation.messages])
  const mergedObservers = useMemo(
    () =>
      mergeFiredObservers(
        sessionObservers,
        firedObservers,
        seenObserversRef.current,
      ),
    [sessionObservers, firedObservers],
  )
  // What the observers did here, for the side panel's Observers section.
  const observerEvents = useMemo(
    () =>
      conversation.messages.filter(
        (m): m is SystemMessage =>
          m.role === 'system' && m.kind === 'observer-fired',
      ),
    [conversation.messages],
  )
  // Registration lookup for observer-fired cards: a fire record carries only
  // the observer id — the observer's conditions and lifecycle live in these rows.
  const observersById = useMemo(
    () => new Map(mergedObservers.map((t) => [t.id, t])),
    [mergedObservers],
  )

  // The strip's rows: this tab's drafts first, then server-queued rows not
  // already covered by a draft or an arrived transcript row (a stale poll
  // must not re-show a message that just drained into the chat). Only the
  // person's own rows: the harness's notices to the agent (observer fires,
  // container reports, sub-agent tasks) park in the same queue but are not
  // messages the person wrote, so they stay out of the strip and off the
  // ↑-to-edit path (`isPersonQueuedRow`).
  const queuedStrip = useMemo(
    () =>
      queuedStripRows(
        queuedDrafts,
        serverQueued,
        conversation.messages,
        heldQueue.order,
      ),
    [queuedDrafts, serverQueued, conversation.messages, heldQueue.order],
  )
  queuedStripRef.current = queuedStrip
  for (const row of queuedStrip) {
    if (isClearCommand(row.text)) clearRowsRef.current.add(row.id)
  }

  const orderedQueue = useMemo(() => {
    if (queueOrder.length === 0) return queuedStrip
    const rank = new Map(queueOrder.map((id, index) => [id, index]))
    return queuedStrip
      .map((row, index) => ({ row, index }))
      .sort(
        (a, b) =>
          (rank.get(a.row.id) ?? queueOrder.length + a.index) -
          (rank.get(b.row.id) ?? queueOrder.length + b.index),
      )
      .map(({ row }) => row)
  }, [queuedStrip, queueOrder])
  stripOrderRef.current = orderedQueue.map((row) => row.id)
  const visibleQueued = useMemo(
    () =>
      orderedQueue.filter(
        (row) =>
          row.id === browsedQueuedId ||
          (!heldQueued.has(row.id) && !removingQueued.has(row.id)),
      ),
    [orderedQueue, browsedQueuedId, heldQueued, removingQueued],
  )
  const visibleQueuedRef = useRef(visibleQueued)
  visibleQueuedRef.current = visibleQueued
  // The strip's drag, arrows and send next: shown in the new order at once, then
  // the harness moves the row; one that already went puts the order back.
  const moveQueuedRow = useCallback(
    async (id: string, beforeId: string | null) => {
      const moveQueued = backend.moveQueued
      if (!moveQueued) return
      const conversationId = conversation.id
      const previous = visibleQueuedRef.current.map((row) => row.id)
      const without = previous.filter((rowId) => rowId !== id)
      const at = beforeId === null ? without.length : without.indexOf(beforeId)
      if (at < 0) return
      setQueueOrder([...without.slice(0, at), id, ...without.slice(at)])
      // A row open in the message box may have left the harness's queue: the
      // next one that is still in it marks the place.
      const anchor = without
        .slice(at)
        .find(
          (rowId) =>
            !heldQueued.has(rowId) ||
            serverQueued.some((row) => row.id === rowId),
        )
      let moved = false
      movesRef.current += 1
      try {
        moved = await moveQueued(conversationId, id, anchor ?? null)
      } catch {
        moved = false
      } finally {
        movesRef.current -= 1
      }
      if (!moved) {
        setQueueOrder(previous)
        onAppendMessage(
          conversationId,
          makeSystemNotice(
            'that message already reached the agent, so it cannot be moved',
            'warn',
          ),
        )
      }
    },
    [
      backend.moveQueued,
      conversation.id,
      onAppendMessage,
      heldQueued,
      serverQueued,
    ],
  )
  /** One that was sent anew in place of a waiting one goes back to where that stood. */
  const keepPlace = useCallback(
    async (from: string, id: string, behind: readonly string[]) => {
      let missed: string | undefined
      for (const next of behind) {
        const moved = await backend
          .moveQueued?.(from, id, next)
          .catch(() => false)
        if (!moved) {
          if (clearRowsRef.current.has(next)) missed ??= next
          continue
        }
        const others = stripOrderRef.current.filter((other) => other !== id)
        const at = others.indexOf(next)
        if (at >= 0)
          setQueueOrder([...others.slice(0, at), id, ...others.slice(at)])
        break
      }
      // One the person removed meanwhile started nothing.
      if (!missed || (await backend.hasMessage?.(from, missed)) === false) {
        return
      }
      onAppendMessage(
        from,
        makeSystemNotice(
          'that message is behind /clear now, so the fresh session gets it',
          'warn',
        ),
      )
    },
    [backend, onAppendMessage],
  )
  const [cancelEditRequest, setCancelEditRequest] = useState(0)
  const sendKey = useSendKey()
  const [sendingNow, setSendingNow] = useState<ReadonlySet<string>>(
    () => new Set(),
  )
  // The strip's Send now. Everything else that waits stays as it is.
  const sendQueuedNow = useCallback(
    async (id: string) => {
      const sendQueued = backend.sendQueued
      if (!sendQueued) return
      const conversationId = conversation.id
      setSendingNow((current) => new Set(current).add(id))
      let refused: string | null = null
      await repickSettledRef.current()
      const sent = await sendQueued(conversationId, id).catch((error) => {
        // A chat whose limits the agent can't be held to: the harness says why.
        if (errorCode(error) === 'limits_not_held') refused = errText(error)
        return null
      })
      setSendingNow((current) => {
        const next = new Set(current)
        next.delete(id)
        return next
      })
      if (sent === 'next') {
        setQueueOrder([
          id,
          ...visibleQueuedRef.current
            .map((row) => row.id)
            .filter((rowId) => rowId !== id),
        ])
      }
      const notice = refused ?? sentNowNotice(sent)
      if (notice) {
        onAppendMessage(conversationId, makeSystemNotice(notice, 'warn'))
      }
    },
    [backend.sendQueued, conversation.id, onAppendMessage],
  )
  // The strip's Edit asks the composer to load one message (see Composer).
  const [editQueuedRequest, setEditQueuedRequest] = useState<
    { id: string; nonce: number; edit?: QueuedEditPayload } | undefined
  >(undefined)
  // The strip's Remove: out of the harness's queue, then out of the strip.
  // A message that already reached the agent stays where it is, and says so.
  const removeQueuedRow = useCallback(
    async (id: string) => {
      const removeQueued = backend.removeQueued
      if (!removeQueued) return
      const conversationId = conversation.id
      const settle = () => {
        removals.delete(id)
        setRemovingQueued((current) => {
          if (!current.has(id)) return current
          const next = new Set(current)
          next.delete(id)
          return next
        })
      }
      setRemovingQueued((current) => new Set(current).add(id))
      let removed = false
      const removal = removeQueued(conversationId, id)
      removals.set(id, removal)
      try {
        removed = await removal
      } catch {
        settle()
        onAppendMessage(
          conversationId,
          makeSystemNotice(
            'could not tell whether that queued message was removed',
            'warn',
          ),
        )
        return
      }
      if (removed) {
        setQueuedDrafts((drafts) => drafts.filter((d) => d.id !== id))
        dropQueued(id)
      } else {
        onAppendMessage(
          conversationId,
          makeSystemNotice(
            'that message already reached the agent, so it cannot be removed',
            'warn',
          ),
        )
      }
      settle()
    },
    [backend.removeQueued, conversation.id, onAppendMessage, dropQueued],
  )

  // What a Stop takes back out of the queue (`stop-queued`): the person's
  // rows in the strip, this tab's drafts with what they carry. Read through a
  // ref so the Stop handler sees the strip as it is at the click.
  const stopPullBackRef = useRef<
    (QueuedRow & {
      draft?: UserMessage
      attachments?: Attachment[]
      canHold?: boolean
    })[]
  >([])
  stopPullBackRef.current = useMemo(() => {
    const seen = new Set<string>(queuedDrafts.map((d) => d.id))
    for (const m of conversation.messages) seen.add(m.id)
    // A message the composer holds is no longer queued; the composer keeps
    // it (a remount moves it into the draft), so Stop does not pull it back.
    // One the harness holds goes nowhere and stays.
    return [
      ...queuedDrafts
        .filter((d) => !heldQueued.has(d.id) && !heldQueue.held.has(d.id))
        .map((d) => ({
          id: d.id,
          text: d.content,
          draft: d,
          attachments: d.attachments,
          canHold: true,
        })),
      // Of one from elsewhere there are the words alone: with files it stays.
      ...serverQueued
        .filter(
          (row) =>
            !row.held &&
            row.plain !== false &&
            isPersonQueuedRow(row) &&
            !seen.has(row.id),
        )
        .map(({ id, text, canHold }) => ({ id, text, canHold })),
    ]
  }, [
    queuedDrafts,
    heldQueued,
    heldQueue.held,
    serverQueued,
    conversation.messages,
  ])

  // Delivery window: the turn stream this tab owned finished normally while
  // messages were still parked — the harness is draining them into the
  // transcript now (`serverWorking` keeps the strip mounted until each
  // drained row arrives and pops its entry). Rows read `delivering…` instead
  // of `queued` for that stretch. The flag is set only by the stream loop's
  // own clean exit — never by /compact's isStreaming toggle, a stream error,
  // or a user stop (a cancelled turn's leftovers land in the transcript
  // unreacted, so `queued` stays truthful there) — and a tab that never
  // owned the stream just keeps `queued` until the rows pop.
  const queuedStripCountRef = useRef(0)
  // Those the harness holds are not being delivered.
  const waitingCount = queuedStrip.filter((row) => !row.held).length
  queuedStripCountRef.current = waitingCount
  // Empty strip: the drain finished. GROWING strip: a fresh message parked
  // (this tab or another) — it belongs to the follow-on turn's queue, so the
  // whole strip honestly reverts to `queued`. Rows popping out (shrinking)
  // keep the flag.
  const prevStripLenRef = useRef(0)
  useEffect(() => {
    const prev = prevStripLenRef.current
    prevStripLenRef.current = waitingCount
    if (waitingCount === 0 || waitingCount > prev) {
      setDrainingQueue(false)
    }
  }, [waitingCount])

  // The conversation id IS the engine session_id (console-<uuid> for chats
  // created here). Matches iii.session.id on every span so the traces UI can
  // group by it.
  const sessionId = conversation.id
  const approvalConversationsRef = useRef(
    conversationsCtx?.conversations ?? [conversation],
  )
  approvalConversationsRef.current = conversationsCtx?.conversations ?? [
    conversation,
  ]
  const approvalSessionMatcher = useCallback(
    (approval: {
      session_id: string
      session_metadata?: Record<string, unknown> | null
    }) =>
      approvalBelongsToConversationTree(
        approval,
        sessionId,
        approvalConversationsRef.current,
      ),
    [sessionId],
  )
  const approvalTreeRevision = (
    conversationsCtx?.conversations ?? [conversation]
  )
    .map((item) => `${item.id}:${item.parentId ?? ''}`)
    .join('|')

  // ↑/↓ browse the queued messages that can be edited (oldest→newest). The
  // composer owns navigation; ChatView just supplies the list and the id of
  // whichever is being edited (for the strip highlight).
  const queuedForEdit = useMemo(
    () =>
      editableRows(
        queuedStrip,
        queuedDrafts,
        backend.editQueued ? serverQueued : [],
        !isStreaming && !serverWorking,
      ).filter((row) => !pendingQueueIds.has(row.id)),
    [
      isStreaming,
      serverWorking,
      queuedStrip,
      queuedDrafts,
      serverQueued,
      backend.editQueued,
      pendingQueueIds,
    ],
  )

  const chatProvider = useMemo(
    () =>
      effectiveProvider(conversation, {
        catalog: modelOptions,
        lockedModel: side?.locked?.model,
      }),
    [conversation, modelOptions, side?.locked?.model],
  )

  const claudeCodeChat =
    claudeAccounts.gate === 'full' && chatProvider === CLAUDE_CODE_PROVIDER
  // A side chat keeps its lock's account (D2, D80); a sub-agent runs on its
  // conversation's. The card and the transcript's account notices offer no
  // other account then, each with its own words.
  const lockedAccount = lockedAccountOf(conversation, Boolean(side))
  // A sub-agent whose parent isn't loaded here: the parent turn's account,
  // as the verbose `harness::status` reports it.
  const parentId = conversation.parentId
  const parentLoaded = Boolean(
    parentId && listedConversations?.some((c) => c.id === parentId),
  )
  const [parentTurnAccount, setParentTurnAccount] =
    useState<TurnAccountRef | null>(null)
  const readsParentTurn =
    claudeCodeChat && lockedAccount === 'sub-agent' && !parentLoaded
  // A new turn of the sub-agent may run on another account: read again then.
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-read per status change
  useEffect(() => {
    if (!readsParentTurn || !parentId) return
    let cancelled = false
    getIiiClient()
      .then((client) => getTurnStatus(client, parentId))
      .then((report) => {
        const account = report?.account
        if (!cancelled) {
          setParentTurnAccount(
            account && typeof account.id === 'string' && account.id
              ? account
              : null,
          )
        }
      })
      .catch(() => {
        // The sub-agent's own resolution stands.
      })
    return () => {
      cancelled = true
    }
  }, [readsParentTurn, parentId, conversation.status])
  // The one resolution the chip, the limit card and Details' row read.
  const accountResolution = claudeCodeChat
    ? chatAccountResolution({
        conversation,
        sideChat: Boolean(side),
        projects: chatProjects.projects,
        global: claudeAccounts.claude?.global ?? null,
        conversations: listedConversations,
        parentTurnAccount: readsParentTurn ? parentTurnAccount : null,
      })
    : null
  // The account every model surface in this chat names for Claude Code
  // (the picker's rows and trigger, the reply header): the chat's own, also
  // while the chat runs on another provider, so a switch shows where it lands.
  const modelSurfaceClaudeAccount =
    claudeAccounts.gate === 'full'
      ? (
          accountResolution ??
          chatAccountResolution({
            conversation,
            sideChat: Boolean(side),
            projects: chatProjects.projects,
            global: claudeAccounts.claude?.global ?? null,
            conversations: listedConversations,
          })
        ).account
      : null
  const providerAccounts = useProviderAccountsValue(
    ownModelList
      ? ownModels.presentProviders
      : (conversationsCtx?.presentProviders ?? NO_PROVIDERS),
    modelSurfaceClaudeAccount,
  )
  const chipAccount =
    !side && wideHeader && accountResolution?.account
      ? {
          id: accountResolution.account,
          name: claudeAccounts.nameOf(accountResolution.account),
          color:
            claudeAccounts.account(accountResolution.account)?.color ?? 'gray',
        }
      : null
  // The limit card (§4.3.4): the last turn failed with the usage limit, or
  // the conversation is idle and its account's reading is at 100 %.
  // The X writes the put-away key outside React; this re-renders to read it.
  const [, setLimitTick] = useState(0)
  const lastFailure = useMemo(
    () => lastTurnFailure(conversation.messages),
    [conversation.messages],
  )
  const limitModel = claudeCodeChat
    ? limitCardModel({
        sessionId: conversation.id,
        failure: lastFailure,
        idle:
          !streamingIndicator &&
          !sessionHydrating &&
          conversation.status !== 'working',
        resolved: accountResolution?.account ?? null,
        account: claudeAccounts.account,
        now: Date.now(),
      })
    : null
  const limitCard =
    limitModel && !readOnly && !limitDismissed(conversation.id, limitModel.key)
      ? limitModel
      : null
  // The card turns to "The limit has reset" (or a reading's card goes) when
  // the window resets: render again then.
  const limitResetsAt = limitModel?.reset ? null : limitModel?.resetsAtMs
  useEffect(() => {
    if (limitResetsAt == null) return
    const wait = limitResetsAt - Date.now()
    if (wait <= 0) return
    const timer = window.setTimeout(
      () => setLimitTick((tick) => tick + 1),
      Math.min(wait + 250, 2 ** 31 - 1),
    )
    return () => window.clearTimeout(timer)
  }, [limitResetsAt])
  /** Pin the conversation: `claude_account` alone, through `session::patch-meta`. */
  const pinConversationAccount = useCallback(
    async (account: string) => {
      if (conversationsCtx) {
        await conversationsCtx.setClaudeAccount(conversation.id, account)
      } else {
        await setConversationAccount(conversation.id, account)
      }
    },
    [conversationsCtx, conversation.id],
  )
  /** "Make Work the global": tmux's answer, or its refusal in the apps' words. */
  const switchGlobalAccount = useCallback(
    async (account: string) => {
      try {
        return await setGlobalAccount(account)
      } catch (err) {
        throw new Error(
          globalRefusal(
            parseAccountsError(err),
            claudeAccounts.nameOf(account),
          ),
        )
      } finally {
        void refreshClaudeAccounts()
      }
    },
    [claudeAccounts],
  )
  const retryFailedTurn = useCallback(async () => {
    await retryTurn(conversation.id)
  }, [conversation.id])

  // Switches of model or harness that did not happen. An Enter pressed while
  // one ran was meant for the other model, so it stays in the composer.
  const [failedSwitches, setFailedSwitches] = useState(0)
  const markStayed = useCallback(
    () => setFailedSwitches((count) => count + 1),
    [],
  )
  const modelSwitch = useModelSwitch({
    backend,
    sessionId: conversation.id,
    harness: harnessId,
    currentModel: effectiveModel,
    models: modelOptions,
    draft: conversation.draft === true,
    // Missing import setup blocks sending, not the selection that completes it.
    disabled:
      executionBlocked ||
      checkingImportedTurn ||
      (streamingIndicator && !picksForQueued) ||
      modelLocked,
    transcript: conversation.messages,
    revision: conversation.updatedAt,
    running: streamingIndicator,
    onSwitch: (model) => {
      onUpdateModel(conversation.id, model)
      setPicks((count) => count + 1)
    },
    onStayed: markStayed,
    onCompacted: (switchApplied) => {
      announcer.announce(
        switchApplied
          ? 'Conversation compacted. Switching models.'
          : 'Conversation compacted. The model switch was not applied.',
      )
    },
  })
  const harnessSwitch = useHarnessSwitch({
    backend,
    sessionId: conversation.id,
    catalog: harnessCatalog,
    onSwitched: (to) => conversationsCtx?.setHarness(conversation.id, to),
    onStayed: markStayed,
    onNotice: (text) => {
      onAppendMessage(conversation.id, makeSystemNotice(text, 'warn'))
      announcer.announceAssertive(text)
    },
  })
  // Synchronous send guard covers the check, confirmation and compaction.
  // `submit` re-checks an imported session itself, so the ref keeps the execution blocks
  // only (see `executionBlocked`), plus a model or harness switch in flight.
  const switching = modelSwitch.pending || harnessSwitch.pending
  submitBlockedRef.current = executionBlocked || switching || stopGoingOut
  // Sends that are not with the harness yet: their folder is checked, their
  // files go up. The next one waits, or it could overtake them.
  const [preparing, setPreparing] = useState(0)
  const composerBlocked =
    submitBlocked ||
    switching ||
    startingModelComing ||
    preparing > 0 ||
    stopGoingOut

  const contextWindow = useMemo(() => {
    const match = modelOptions.find((o) => o.id === effectiveModel)
    return match?.contextWindow
  }, [modelOptions, effectiveModel])

  /* What the send path may do with an attached picture. `undefined` when the
 catalog has no row or the router said nothing — the attachment router
 treats that as "send it", so a missing capability flag never silently
 eats an image. */
  const modelVision = useMemo(() => {
    const match = modelOptions.find((o) => o.id === effectiveModel)
    return match?.supportsVision
  }, [modelOptions, effectiveModel])
  visionRef.current = { supports: modelVision, model: effectiveModel }

  /* Injected session chips (the `chat` extension slot), rendered in the
   * header's right cluster where the built-in context meter sits. A chip
   * with id `context` supersedes the estimate-based ContextUsage meter —
   * workers with real per-turn numbers own the surface. */
  const extSessionChips = useExtSessionChips()
  const sessionChips = useMemo(() => {
    if (extSessionChips.length === 0) return null
    return [...extSessionChips].sort(compareChips).map((chip) => {
      const Chip = chip.render
      return (
        <Chip
          key={chip.id}
          sessionId={conversation.id}
          modelId={effectiveModel ?? undefined}
          contextWindow={contextWindow}
          isStreaming={streamingIndicator}
        />
      )
    })
  }, [
    extSessionChips,
    conversation.id,
    effectiveModel,
    contextWindow,
    streamingIndicator,
  ])
  const hasInjectedContextChip = extSessionChips.some(
    (chip) => chip.id === 'context',
  )

  /* The context meter reads the harness's own accounting for the last
   * generate step, once the transcript is ready and again each time a turn
   * ends; the estimate inside ContextUsage only stands in before the first
   * generate. Kept across a turn so the bar does not fall back to the
   * estimate mid-stream. Keyed on the harness too: after a switch the new
   * agent has no turn yet, so the old agent's report must not stand. */
  const [contextReport, setContextReport] = useState<{
    id: string
    harness: string | undefined
    report: ContextUsageReport
  } | null>(null)
  useEffect(() => {
    const contextUsage = backend.contextUsage
    if (
      !contextUsage ||
      conversation.draft ||
      conversation.hydrated === false ||
      streamingIndicator
    )
      return
    let alive = true
    void contextUsage(conversation.id)
      .then((report) => {
        if (alive && report !== null)
          setContextReport({
            id: conversation.id,
            harness: conversation.harness,
            report,
          })
      })
      .catch(() => {})
    return () => {
      alive = false
    }
  }, [
    backend.contextUsage,
    conversation.id,
    conversation.draft,
    conversation.hydrated,
    conversation.harness,
    streamingIndicator,
  ])
  // One read for the strip and the context pane's Checklists.
  const checklists = useChecklist({
    read: backend.checklist,
    conversationId: conversation.id,
    draft: Boolean(conversation.draft),
    // The connection state too: a read lost to a drop is made again on
    // reconnect. And the harness: another harness's session carries no list.
    refreshKey: `${checklistRefreshKey(conversation.messages)}|${connectionState ?? ''}|${conversation.harness ?? ''}`,
    streaming: streamingIndicator,
  })
  const reportedContext =
    contextReport?.id === conversation.id &&
    contextReport.harness === conversation.harness
      ? contextReport.report
      : undefined
  /* Auto-compact (chat-projects phase 3, D164): the setting chain as the
   * engine resolves it (conversation, project, global; a side chat follows
   * its conversation, read from the engine when it isn't loaded here),
   * measured on the last reported `usable`. The meter's tick, its line and
   * the header chip read this one value between turns; while a turn runs
   * they read the value the turn froze, as the harness does. */
  const sideChatParent = useSideChatParent({
    conversation,
    conversations: listedConversations,
    enabled: chatCaps.autocompact,
  })
  const resolvedAutocompact = chatCaps.autocompact
    ? conversationAutocompact({
        conversation,
        projects: chatProjects.projects,
        global: chatSettings.autocompact,
        conversations: listedConversations,
        parent: sideChatParent,
      })
    : null
  const autocompact = useTurnAutocompact({
    sessionId: conversation.id,
    running: chatCaps.autocompact && streamingIndicator && !conversation.draft,
    between: resolvedAutocompact
      ? {
          effective: effectiveTokens(
            resolvedAutocompact.tokens,
            reportedContext?.usable,
          ),
          rule: resolvedAutocompact.rule,
        }
      : null,
    observe: backend.onTurnAutocompact,
  })
  // The chip is for wide surfaces only (D138), like the account chip.
  const chipAutocompact =
    !side && wideHeader && autocompact?.effective != null
      ? autocompact.effective
      : null

  /* Injected turn summaries live beside the composer rather than in the
   * transcript. Workers own their data and subscribe by session id; the host
   * only gives them the active turn state. */
  const extSessionTurnSummaries = useExtSessionTurnSummaries()
  const sessionTurnSummaries = useMemo(() => {
    if (extSessionTurnSummaries.length === 0) return null
    return [...extSessionTurnSummaries].sort(compareChips).map((summary) => {
      const Summary = summary.render
      return (
        <div key={summary.id} className="chat-turn-summary-presence">
          <div className="chat-turn-summary-presence-inner">
            <Summary
              sessionId={conversation.id}
              isStreaming={streamingIndicator}
            />
          </div>
        </div>
      )
    })
  }, [extSessionTurnSummaries, conversation.id, streamingIndicator])

  // Worker settings for this session, beside the model picker (or, placed in
  // the project strip, after the folder). Writes go through the console's own
  // metadata writer (never the worker's), so they cannot race the
  // model/thinking writes and apply from the next turn on.
  const extComposerControls = useExtComposerControls()
  const setSessionMetadata = conversationsCtx?.setSessionMetadata
  // The same test as `agentPicker` below: without the picker, `agent` controls sit in the Options list.
  const hasAgentPicker = !!conversationsCtx && !side
  const composerControls = useMemo(() => {
    if (!setSessionMetadata) return null
    // The judge worker's picker appears only once its hub runs; until then
    // the Judge row offers to set one up, so there is always a way in.
    const controls: ComposerControlRegistration[] = [
      ...[...extComposerControls].sort(compareChips),
    ]
    if (
      backend.id === 'real' &&
      !controls.some((control) => control.id === JUDGE_CONTROL_ID)
    ) {
      controls.push(JUDGE_SETUP_CONTROL)
    }
    if (controls.length === 0) return null
    const metadata = conversation.sessionMetadata ?? {}
    const setMetadata = (patch: Record<string, unknown>) =>
      setSessionMetadata(conversation.id, patch)
    return composerControlNodes(
      controls,
      {
        sessionId: conversation.id,
        isStreaming: streamingIndicator,
        metadata,
        setMetadata,
        workingDir: conversationWorkingDir,
        locked: streamingIndicator || harnessBlocked,
        agentProfile: conversation.agentProfile,
      },
      hasAgentPicker,
    )
  }, [
    extComposerControls,
    setSessionMetadata,
    backend.id,
    conversation.id,
    conversation.sessionMetadata,
    conversation.agentProfile,
    conversationWorkingDir,
    streamingIndicator,
    harnessBlocked,
    hasAgentPicker,
  ])

  const extComposerActions = useExtComposerActions()
  /* A worker's composer action may bring a palette row and a key (the voice
   * worker's Dictate). They join this pane's commands, so the key fires only
   * while focus is in this chat and the palette lists them as `Chat: …`. */
  useEffect(() => {
    if (!commands) return
    const rows = extComposerActions
      .filter((action) => action.command)
      .map((action) => ({ id: `action-${action.id}`, ...action.command! }))
    if (rows.length === 0) return
    return commands.register(rows)
  }, [commands, extComposerActions])

  /* The mic is always there: until the voice worker's own registers (a new
   * stack has no voice worker), the ADE's stand-in offers to set voice up. */
  const composerActions = useMemo(() => {
    const nodes = [...extComposerActions].sort(compareChips).map((action) => {
      const Action = action.render
      return (
        <Action
          key={action.id}
          sessionId={conversation.id}
          isStreaming={streamingIndicator}
        />
      )
    })
    if (!extComposerActions.some((action) => action.id === VOICE_ACTION_ID)) {
      nodes.unshift(<VoiceSetupMic key="voice-setup" />)
    }
    return nodes
  }, [extComposerActions, conversation.id, streamingIndicator])

  /* Shared live region: SR announcements for auto-accept, stop-reason
   * notices, and compaction markers route through this hook. Sighted
   * users see the same messages in the transcript; visually-impaired
   * users hear them via the polite/assertive ARIA live regions
   * rendered at the bottom of the component. */
  const announcer = useLiveAnnouncer()
  const announcedApprovalIdsRef = useRef(new Set<string>())

  /* Wrap the backend's resolver in a stable callback so MessageList
   * row-level memoization isn't broken by a fresh lambda identity on
   * every render, and so the auto-accept hook's deps don't shift
   * every render. */
  const resolveApproval = useMemo(() => {
    const fn = backend.resolveApproval
    if (!fn) return undefined
    return (
      sessionId: string,
      functionCallId: string,
      decision: 'allow' | 'deny',
      namespace?: string,
      pendingAt?: number,
    ) => fn(sessionId, functionCallId, decision, { namespace, pendingAt })
  }, [backend])

  // Approval UI + `approval::*` RPC require BOTH the harness AND the optional
  // standalone approval-gate worker. The gate owns `approval::*`; without it,
  // enabling approval would call functions nobody hosts, so we treat approval
  // as off and let calls run ungated.
  const approvalEnabled =
    backend.id === 'real' &&
    (conversationsCtx
      ? isHarnessAvailable(conversationsCtx.harnessStatus) &&
        conversationsCtx.approvalGateAvailable
      : false)
  const approvalSettings = useApprovalSettings(sessionId, approvalEnabled)

  const handleApprovalEvent = useCallback(
    (event: ApprovalStreamEvent) => {
      if (event.kind === 'fcall-start') {
        const existing = event.functionCallId
          ? messagesRef.current.find(
              (message): message is FunctionCallMessage =>
                message.role === 'function-call' &&
                message.functionCallId === event.functionCallId,
            )
          : undefined
        const announcementId = event.functionCallId ?? existing?.id
        if (
          !announcementId ||
          !announcedApprovalIdsRef.current.has(announcementId)
        ) {
          if (announcementId) {
            announcedApprovalIdsRef.current.add(announcementId)
          }
          announcer.announceAssertive(
            actionRequiredText(
              event.functionId,
              event.namespace,
              event.filesystemAccess?.requestedRoot,
            ),
          )
        }
        if (existing) {
          // Delivered after the call already ran (unordered against the
          // transcript's events): the prompt must not reopen.
          if (isCallSettled(existing)) return
          onPatchMessage(conversation.id, existing.id, (row) => ({
            pendingApproval: true,
            running: false,
            ...heldCall(event, row as FunctionCallMessage),
            functionCallId: event.functionCallId,
            sessionId: event.sessionId,
            namespace: event.namespace,
            filesystemAccess: event.filesystemAccess,
            pendingAt: event.pendingAt,
          }))
          return
        }
        const message: FunctionCallMessage = {
          id: uid(),
          role: 'function-call',
          functionId: event.functionId,
          input: event.input,
          inputExcerpt: true,
          running: false,
          pendingApproval: true,
          functionCallId: event.functionCallId,
          sessionId: event.sessionId,
          namespace: event.namespace,
          filesystemAccess: event.filesystemAccess,
          pendingAt: event.pendingAt,
          createdAt: Date.now(),
        }
        onAppendMessage(conversation.id, message)
        return
      }

      const existing = messagesRef.current.find(
        (message): message is FunctionCallMessage =>
          message.role === 'function-call' &&
          message.functionCallId === event.functionCallId,
      )
      announcedApprovalIdsRef.current.delete(event.functionCallId)
      if (existing) {
        onPatchMessage(conversation.id, existing.id, {
          pendingApproval: false,
          // A release delivered late, or twice, after the result landed
          // would otherwise leave the card spinning until the turn ends.
          ...(event.running && !isCallSettled(existing)
            ? { running: true }
            : {}),
        })
      }
    },
    [
      announcer.announceAssertive,
      conversation.id,
      onAppendMessage,
      onPatchMessage,
    ],
  )

  // Subagent approvals may arrive after the parent `harness::spawn` turn has
  // completed. Keep this watcher alive for the selected conversation, with a
  // catch-up read whenever its child-session tree changes.
  useEffect(() => {
    const watchApprovals = backend.watchApprovals
    if (!approvalEnabled || !watchApprovals) return
    return watchApprovals(
      {
        sessionId,
        approvalGateAvailable: approvalEnabled,
        approvalSessionMatcher,
        refreshKey: approvalTreeRevision,
      },
      handleApprovalEvent,
    )
  }, [
    approvalEnabled,
    approvalSessionMatcher,
    approvalTreeRevision,
    backend.watchApprovals,
    handleApprovalEvent,
    sessionId,
  ])

  // The stack's default folder, resolved once (cached page-wide): pre-fills
  // fresh drafts below and keeps the launch folder selectable after a chat
  // re-scopes elsewhere.
  const [defaultWorkingDir, setDefaultWorkingDir] = useState<string | null>(
    null,
  )
  // The default comes from the harness, which a starting stack brings up
  // last: both lookups below run again once it is there, so a page opened
  // early still starts new chats in the project folder. Its worker shows up
  // before its functions register, so they also run again when the folder
  // catalogue (registered with `harness::filesystem::info`) arrives.
  const harnessReady = conversationsCtx
    ? isHarnessAvailable(conversationsCtx.harnessStatus)
    : false
  const harnessFolders = chatCaps.folders
  // biome-ignore lint/correctness/useExhaustiveDependencies: harnessFolders re-runs the lookup once the harness's functions register.
  useEffect(() => {
    if (!workingDirEnabled || !harnessReady) return
    let cancelled = false
    void fetchDefaultWorkingDir().then((dir) => {
      if (!cancelled) setDefaultWorkingDir(dir)
    })
    return () => {
      cancelled = true
    }
  }, [workingDirEnabled, harnessReady, harnessFolders])

  // Default a fresh draft to the last-used harness project (the catalog in
  // data/harness-projects.json), falling back to the stack's launch dir
  // (MOT-3897) when nothing was ever picked. Shell-validated, set only while
  // the chat is still an untouched draft (prefillWorkingDir re-checks under
  // the patch so an explicit pick or the first send racing this fetch wins).
  // Visible immediately in the picker chip — a default, not a silent one.
  const prefillWorkingDir = conversationsCtx?.prefillWorkingDir
  // biome-ignore lint/correctness/useExhaustiveDependencies: harnessFolders re-runs the prefill once the harness's functions register.
  useEffect(() => {
    if (!workingDirEnabled || !harnessReady || !prefillWorkingDir) return
    if (!conversation.draft || conversation.workingDir != null) return
    let cancelled = false
    void fetchNewChatWorkingDir().then((dir) => {
      if (!cancelled && dir) prefillWorkingDir(conversation.id, dir)
    })
    return () => {
      cancelled = true
    }
  }, [
    workingDirEnabled,
    harnessReady,
    harnessFolders,
    prefillWorkingDir,
    conversation.draft,
    conversation.workingDir,
    conversation.id,
  ])

  // A sub-agent's folder is the one its spawn chose (often a run worktree):
  // when it is gone, the chat is never moved to the default project behind
  // the person's back. `undefined` tells the caller the folder is missing.
  const keepMissingWorkingDir = Boolean(conversation.parentId)
  const reconcileWorkingDir = useCallback(
    (dir: string): Promise<string | null | undefined> => {
      const active = workingDirActivationRef.current
      if (active?.path === dir) return active.promise

      const token = Symbol(dir)
      setWorkingDirResolving(true)
      const promise = activateWorkingDir(dir)
        .then((result) => {
          if (workingDirRef.current !== dir) return workingDirRef.current

          // Confirmed gone, whether or not a fallback resolved: a
          // sub-agent's send stops here, and one that waited for this check
          // does not go to another folder by itself.
          const gone =
            result.status === 'recovered' ||
            (result.status === 'unavailable' && result.missing)
          if (gone) setHeldSendDrops((count) => count + 1)
          if (keepMissingWorkingDir && gone) return undefined
          const next = result.path
          if (result.status === 'unavailable') return next
          if (result.status === 'recovered') setDefaultWorkingDir(next)
          if (next !== null) void syncEditorWorkspace(next)
          if (result.status === 'recovered' || next !== dir) {
            workingDirRef.current = next
            onUpdateWorkingDir(conversation.id, next)
            if (
              result.status === 'recovered' &&
              !conversation.draft &&
              next !== dir
            ) {
              onAppendMessage(
                conversation.id,
                makeWorkingDirNotice({
                  path: next,
                  previousPath: dir,
                  cause: next === null ? 'unavailable' : 'recovered',
                }),
              )
            }
          }
          return next
        })
        .finally(() => {
          if (workingDirActivationRef.current?.token !== token) return
          workingDirActivationRef.current = null
          setWorkingDirResolving(false)
        })
      workingDirActivationRef.current = { path: dir, token, promise }
      return promise
    },
    [
      conversation.draft,
      conversation.id,
      keepMissingWorkingDir,
      onAppendMessage,
      onUpdateWorkingDir,
    ],
  )

  // Temporary Harness projects can disappear between turns. Reconcile only
  // the conversation's current scope; per-turn filesystem metadata remains
  // bound to the original path for historical review.
  // A sub-agent's folder is its spawn's (often a run worktree removed when
  // the run ends): opening the chat only shows it, never moves it to the
  // default project. A send still reconciles, like any chat.
  useEffect(() => {
    if (!workingDirEnabled || conversation.draft || streamingIndicator) return
    if (conversation.parentId) return
    const dir = conversation.workingDir
    if (!dir) return
    void reconcileWorkingDir(dir)
  }, [
    workingDirEnabled,
    conversation.draft,
    conversation.parentId,
    conversation.workingDir,
    streamingIndicator,
    reconcileWorkingDir,
  ])

  // The worktrees tab, claim/release, and the landed / land-blocked live
  // events all require the optional `worktree` worker; gate the whole surface
  // on its presence like shell above.
  const worktreeEnabled =
    backend.id === 'real' &&
    (conversationsCtx ? conversationsCtx.worktreeAvailable : false)

  const handleAlwaysAllow = useMemo(() => {
    const resolveFn = backend.resolveApproval
    if (!resolveFn) return undefined
    return async (
      sId: string,
      functionCallId: string,
      functionId: string,
      namespace?: string,
      pendingAt?: number,
    ) => {
      let approved = false
      try {
        // Answered first: an answer that decided nothing leaves no grant.
        await resolveFn(sId, functionCallId, 'allow', { namespace, pendingAt })
        approved = true
        // The gate reads the grants of the chat that made the call, and that
        // can be a sub-agent's.
        if (sId === sessionId) {
          await approvalSettings.approveAlways(functionId, namespace)
        } else {
          await approveAlways(sId, functionId, namespace)
        }
      } catch (err) {
        // Said in the chat: the card shows no error once the call left it.
        onAppendMessage(
          sessionId,
          makeSystemNotice(
            `“approve always” was not saved for ${functionId}: ${err instanceof Error ? err.message : String(err)}`,
            'warn',
          ),
        )
        if (!approved) throw err
        return
      }
      announcer.announce(approvedAlwaysText(functionId, namespace))
    }
  }, [backend, approvalSettings, announcer, sessionId, onAppendMessage])

  const filesystemGrants = useFilesystemGrants(sessionId)
  const [filesystemDialogOpen, setFilesystemDialogOpen] = useState(false)
  const handleManageFilesystemAccess = useCallback(() => {
    setFilesystemDialogOpen(true)
  }, [])

  const handleFilesystemResolve = useMemo(() => {
    const resolveFn = backend.resolveApproval
    if (!resolveFn) return undefined
    return async (
      sId: string,
      functionCallId: string,
      action: FilesystemAccessAction,
      namespace?: string,
      pendingAt?: number,
    ) => {
      const requestedRoot = messagesRef.current.find(
        (m): m is FunctionCallMessage =>
          m.role === 'function-call' && m.functionCallId === functionCallId,
      )?.filesystemAccess?.requestedRoot

      if (action === 'deny') {
        await resolveFn(sId, functionCallId, 'deny', { pendingAt })
        announcer.announce(
          filesystemDecisionText(
            requestedRoot
              ? `denied filesystem access to ${requestedRoot}`
              : 'denied filesystem access',
            namespace,
          ),
        )
        return
      }

      await resolveFn(sId, functionCallId, 'allow', {
        accessDuration: action,
        namespace,
        pendingAt,
      })
      if (requestedRoot && (action === 'session' || action === 'always')) {
        filesystemGrants.addOptimistic(requestedRoot)
      }
      if (requestedRoot) {
        announcer.announce(
          filesystemDecisionText(
            action === 'session'
              ? `allowed ${requestedRoot} for this session`
              : action === 'always'
                ? `permanently allowed ${requestedRoot}`
                : `allowed ${requestedRoot} for this call`,
            namespace,
          ),
        )
      }
    }
  }, [backend, announcer, filesystemGrants])

  const ensureSession = conversationsCtx?.ensureSession

  // Composer draft persistence: the live text is recorded per conversation
  // (and, for server-backed sessions, saved through the debounced
  // `session::set-draft`) so a page refresh restores what was typed.
  // `getDraftText` already falls back to the meta-restored value — no `??`
  // here, or a known-emptied draft (sent message) would resurrect the stale
  // boot snapshot on switch-back. The direct read covers ctx-less mounts
  // (Storybook).
  const composerInitialText = conversationsCtx
    ? conversationsCtx.getDraftText(conversation.id)
    : conversation.draftText
  // What came back into the composer was sent from there, or thrown away.
  const onDraftChange = useCallback(() => {
    const id = conversation.id
    const empty =
      !conversationsCtx?.getDraftText(id)?.trim() &&
      !conversationsCtx?.getDraftAttachments(id)?.length
    if (empty) composerEmptied(id)
  }, [conversationsCtx, conversation.id])
  // The claimed words that are a message even when they read like a command.
  const messageRef = useRef<string | null>(null)
  const handleComposerTextChange = useCallback(
    (text: string, places?: DraftPlaces) => {
      // Edited, the words are the person's again and can be a command.
      messageRef.current = null
      // The composer reports only what somebody changed, never the draft it
      // was opened with.
      onUsed?.()
      conversationsCtx?.setDraftText(conversation.id, text, places)
      onDraftChange()
    },
    [conversationsCtx, conversation.id, onDraftChange, onUsed],
  )
  const claimComposerSend = useCallback(() => {
    const message = draftSendIsMessage(conversation.id)
    const text = claimDraftSend(conversation.id)
    messageRef.current = message ? (text ?? null) : null
    return text
  }, [conversation.id])
  // The chips follow the same route as the text. The composer is remounted
  // per conversation (ChatPanel keys this view), so without the seed every
  // switch dropped them — the reported bug. `getDraftAttachments` falls back
  // to the meta-restored list itself; no `??` here for the same reason as
  // the text above.
  const composerInitialAttachments = conversationsCtx
    ? conversationsCtx.getDraftAttachments(conversation.id)
    : conversation.draftAttachments
  const storedDraft = useMemo(
    () =>
      conversationsCtx
        ? () => ({
            text: conversationsCtx.getDraftText(conversation.id) ?? '',
            attachments:
              conversationsCtx.getDraftAttachments(conversation.id) ?? [],
          })
        : undefined,
    [conversationsCtx, conversation.id],
  )
  const handleComposerAttachmentsChange = useCallback(
    (attachments: Attachment[], change: DraftAttachmentChange) => {
      if (change.reason !== 'hydrate') onUsed?.()
      if (composerGeneration === composerGenerationRef.current) {
        conversationsCtx?.setDraftAttachments(
          conversation.id,
          attachments,
          change,
        )
        onDraftChange()
        return
      }
      const all = withLateFiles(
        conversationsCtx?.getDraftAttachments(conversation.id) ?? [],
        attachments,
      )
      if (!all) return
      conversationsCtx?.setDraftAttachments(conversation.id, all, change)
      onDraftChange()
      for (const refill of composerRefills.get(conversation.id) ?? []) refill()
    },
    [
      conversationsCtx,
      conversation.id,
      composerGeneration,
      onDraftChange,
      onUsed,
    ],
  )
  // Chips restored from a parked draft arrive as name/type/size only. Fetch
  // their bytes in the background and rebuild the `File` (and thumbnail) so a
  // send expands them exactly like a fresh pick; the chips show at once, and
  // one that cannot be fetched stays as it is (its stored reference still
  // sends). Stable callbacks in the deps: the context VALUE is rebuilt every
  // render, and re-running on each would start duplicate fetches.
  const getDraftAttachments = conversationsCtx?.getDraftAttachments
  const setDraftAttachments = conversationsCtx?.setDraftAttachments
  // By which chips lack theirs: one can get its stored copy long after the chat
  // was opened, when its session takes over what was written before.
  const unfetched = getDraftAttachments?.(conversation.id)
    ?.filter(needsHydration)
    .map((a) => a.id)
    .join(' ')
  useEffect(() => {
    if (backend.id !== 'real' || !getDraftAttachments || !setDraftAttachments)
      return
    const conversationId = conversation.id
    const chips = getDraftAttachments(conversationId)
    if (!unfetched || !chips) return
    let cancelled = false
    void hydrateDraftAttachments(conversationId, chips).then((patches) => {
      if (cancelled || patches.size === 0) return
      // Re-read: the user may have attached or removed chips meanwhile.
      const live = getDraftAttachments(conversationId) ?? []
      setDraftAttachments(
        conversationId,
        live.map((a) => {
          const patch = patches.get(a.id)
          return patch && !a.file ? { ...a, ...patch } : a
        }),
        { reason: 'hydrate' },
      )
    })
    return () => {
      cancelled = true
    }
  }, [
    backend.id,
    conversation.id,
    unfetched,
    getDraftAttachments,
    setDraftAttachments,
  ])

  const importStatusPendingRef = useRef(false)
  // The side chat quote riding on the submit in flight. It is reported sent
  // the moment the message goes out (appended or queued), not when the turn
  // it starts ends; a send that stops short keeps the quote in its chip and
  // gives the composer back only the question.
  const sendingQuoteRef = useRef<{ prefix: string; sent: () => void } | null>(
    null,
  )
  const markQuoteSent = useCallback(() => {
    const quote = sendingQuoteRef.current
    sendingQuoteRef.current = null
    quote?.sent()
  }, [])
  // A message as it was typed, without the side chat's quote.
  const asTyped = useCallback((payload: ComposerSubmitPayload) => {
    const prefix = sendingQuoteRef.current?.prefix
    const lead = prefix && payload.text.startsWith(prefix) ? prefix.length : 0
    return {
      text: payload.text.slice(lead),
      attachments: shiftOffsets(payload.attachments, -lead),
    }
  }, [])
  const putDraftBack = useCallback(
    (payload: ComposerSubmitPayload) => {
      if (!conversationsCtx) return
      // A send the composer still has to make clears the draft: that comes
      // first, or it would clear this one.
      flushSync(() => {})
      conversationsCtx.endFirstSend?.(conversation.id)
      // Added to what is there: the composer may hold newer text, and a
      // message the side panel sends never was its draft.
      const copy = { id: 'not-sent', ...asTyped(payload) }
      putBack(conversation.id, [copy])
      refillComposers(conversation.id)
      return copy
    },
    [conversationsCtx, putBack, asTyped, conversation.id],
  )
  const freshSession = useFreshSession(conversation.id)
  const armThisChat = useCallback(() => {
    armFreshSession(conversation.id)
    announcer.announce('Your next message starts a fresh session.')
  }, [conversation.id, announcer])
  const keepThisSession = () => {
    armFreshSession(conversation.id, false)
    announcer.announce('Your next message goes on in the current session.')
    // The button goes away with the focus on it. A side chat's composer is
    // not on the bus.
    if (!side) requestComposerFocus(composerId)
    else {
      viewRef.current
        ?.querySelector<HTMLElement>('[contenteditable="true"]')
        ?.focus()
    }
  }
  // A side chat runs on its conversation's harness, whose controls it hides.
  const clearCatalog = useHarnessCatalog(
    chatCaps.harnesses && conversationsCtx !== null,
  )
  const clearHarness = harnessEntry(
    clearCatalog,
    side ? (conversation.harness ?? DEFAULT_HARNESS_ID) : harnessId,
  )
  const cannotClear = clearHarness.capabilities.clear
    ? null
    : clearHarness.id === DEFAULT_HARNESS_ID
      ? 'Needs a newer harness worker.'
      : `${clearHarness.name} can't start a fresh session in this chat.`
  const cannotClearRef = useRef(cannotClear)
  cannotClearRef.current = cannotClear
  // Whether this view is still there when something it started answers.
  const onScreenRef = useRef(false)
  useEffect(() => {
    onScreenRef.current = true
    return () => {
      onScreenRef.current = false
    }
  }, [])
  const chatCommands = useChatCommands({
    conversationId: conversation.id,
    harness: harnessUi ? harnessId : undefined,
    enabled: backend.id === 'real' && !readOnly,
    loading: !chatCaps.loaded,
    inSideChat: Boolean(side),
    sideChats: chatCaps.sideChats,
    agentHasSideChats: harnessControls.side_chats === true,
    hasReply: conversation.messages.some((m) => m.role === 'assistant'),
    modelFixed: side
      ? "A side chat keeps its conversation's model."
      : !harnessControls.model
        ? `${harness.name} chooses its model itself.`
        : modelLocked
          ? "This chat's agent sets its model."
          : streamingIndicator
            ? 'The model can be changed once this reply has ended.'
            : modelSwitch.pending || harnessSwitch.pending
              ? 'This chat is changing its model or harness right now.'
              : null,
    modelIsTheAgents: !side && !harnessControls.model,
    openModelPicker: handleOpenModelPicker,
    clearFixed:
      cannotClear ??
      (conversation.parentId && !side
        ? 'This chat belongs to a sub-agent. Clear the chat that started it.'
        : saidSinceFresh(conversation.messages)
          ? null
          : 'This session is fresh already.'),
    armFreshSession: armThisChat,
    showSideChat: (id) => {
      if (onScreenRef.current) openSideChat(id)
      return onScreenRef.current
    },
    addToDraft: (id, typed) => {
      putBack(id, [{ id: 'side-chat', ...typed }])
      return conversationsCtx?.getDraftText(id)
    },
    giveBack: async (typed) => {
      await composerCleared()
      putDraftBack(typed)
    },
    stopCount: () => stops.get(conversation.id) ?? 0,
    warn: (text) =>
      onAppendMessage(conversation.id, makeSystemNotice(text, 'warn')),
    say: (text) => onAppendMessage(conversation.id, makeSystemNotice(text)),
  })
  const runChatCommandRef = useRef(chatCommands.run)
  runChatCommandRef.current = chatCommands.run
  // An engine side chat sends no model or option: the harness runs it on
  // its lock (chat-projects §2.2), and refuses a different value.
  const sideLocked = Boolean(side?.locked)
  const sideLockedModel = side?.locked?.model ?? null
  const isNewChat = conversation.draft === true
  /** Tells the composer that the send being prepared is with the harness. */
  const handedOverRef = useRef<() => void>(() => {})
  const beginFirstSend = conversationsCtx?.beginFirstSend
  const sendKept = useCallback(
    async (
      submitted: ComposerSubmitPayload,
      messageId: string,
      kept: Kept,
      isBack: () => void,
      order: SendInOrder,
    ) => {
      const restoreDraft = (back: ComposerSubmitPayload) => {
        const copy = putDraftBack(back)
        isBack()
        return copy
      }
      const handedOver = handedOverRef.current
      handedOverRef.current = () => {}
      const conversationId = conversation.id
      let payload = submitted
      // Before anything waits: the composer empties itself next, which is not
      // the person throwing the unsent chat and its files away.
      if (conversation.draft) beginFirstSend?.(conversationId)
      if (submitBlockedRef.current || isStopGoingOut(conversationId)) {
        await composerCleared()
        restoreDraft(payload)
        onAppendMessage(
          conversation.id,
          makeSystemNotice(
            'the chat could not send just then. Your message is back in the composer.',
            'warn',
          ),
        )
        return
      }
      // Also right after it got its session: the bytes are the browser's until
      // the session has them.
      if (payload.attachments.some(isNameOnly)) {
        const read = await withBytes(conversationId, payload.attachments)
        if (read.lost.length > 0) {
          restoreDraft(payload)
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              `${read.lost.join(', ')} could not be read back, so nothing was sent. Remove it and attach it again.`,
              'warn',
            ),
          )
          return
        }
        payload = { ...payload, attachments: read.attachments }
      }
      // A message never runs in a mode other than the one just picked.
      const harnessBefore = harnessSendRef.current.harness
      const stopsBefore = stops.get(conversationId) ?? 0
      // Stop gives back what waits, as it does with the queue.
      const stopped = () => {
        if ((stops.get(conversationId) ?? 0) === stopsBefore) return false
        restoreDraft(payload)
        onAppendMessage(conversationId, makeSystemNotice(pulledBackNotice(1)))
        return true
      }
      const optionsChange = optionChanges(conversationId, harnessBefore)
      if (optionsChange) {
        try {
          await optionsChange
        } catch (err) {
          restoreDraft(payload)
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              `the agent's option was not changed, so nothing was sent — ${errText(err)}`,
              'error',
            ),
          )
          return
        }
        if (stopped()) return
        // The rest of this send has the model of the harness it started in.
        if (harnessSendRef.current.harness !== harnessBefore) {
          restoreDraft(payload)
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              'the chat moved to another harness, so nothing was sent.',
              'warn',
            ),
          )
          return
        }
      }
      // Only the session's first send carries the prompt selection and the
      // agent; the harness inherits them afterwards and refuses a repeated
      // options.agent (see selectionForSend / agentIdForSend). Gate on a row
      // a turn produced rather than a user row: if an earlier send failed
      // before a turn ran, there is nothing to inherit yet and the retry
      // must carry the prompt again. Function-call rows count as well as
      // assistant text: a turn ran, and a first turn that ends on
      // harness::ask produces only calls (see turnEstablishedFrom).
      let turnEstablished = turnEstablishedFrom(messagesRef.current)
      if (imported) {
        const preparing = !isStreaming && !serverWorking
        if (preparing && importStatusPendingRef.current) {
          await composerCleared()
          restoreDraft(payload)
          return
        }
        if (preparing) {
          importStatusPendingRef.current = true
          setImportedTurnEstablished(null)
        }
        try {
          turnEstablished = Boolean(
            (await getTurnStatus(await getIiiClient(), conversationId))
              ?.turn_id,
          )
          setImportedTurnEstablished(turnEstablished)
          setImportTurnError(null)
        } catch (error) {
          setImportTurnError(errText(error))
          restoreDraft(payload)
          return
        } finally {
          if (preparing) importStatusPendingRef.current = false
        }
        if (
          !turnEstablished &&
          (!conversation.model || !conversation.workingDir)
        ) {
          restoreDraft(payload)
          return
        }
      }

      // Steering a discovered/sub-agent session: inherit the model the
      // transcript shows when the conversation carries none of its own. The
      // catalog-resolved id goes first: a profile's plain router id
      // (`claude-code/claude-haiku-5-5`) would otherwise reach the backend
      // without its provider, which then guesses one from the name.
      const model = effectiveModel ?? conversation.model ?? sideLockedModel
      if (!model) {
        await composerCleared()
        restoreDraft(payload)
        onAppendMessage(
          conversationId,
          makeSystemNotice('select a model before sending.', 'warn'),
        )
        return
      }

      // Materialise draft conversations in session-manager before the first
      // write (no-op for existing sessions and mock backends).
      if (backend.id === 'real' && ensureSession) {
        try {
          await ensureSession(conversationId, payload.text)
          kept.hasSession()
        } catch (err) {
          // Nothing was sent: the text goes back into the composer (and into
          // the new chat's saved draft) rather than being lost with the error.
          restoreDraft(payload)
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              `could not create the session — ${err instanceof Error ? err.message : String(err)}`,
              'error',
            ),
          )
          return
        }
      }

      let workingDirForSend = conversation.workingDir
      if (workingDirEnabled && workingDirForSend) {
        const reconciled = await reconcileWorkingDir(workingDirForSend)
        if (reconciled === undefined) {
          // A sub-agent's folder is gone: nothing is sent, the text goes
          // back into the composer, and the person picks where it runs.
          restoreDraft(payload)
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              `this sub-agent's folder no longer exists (${workingDirForSend}). Pick a folder in the composer to continue.`,
              'warn',
            ),
          )
          return
        }
        workingDirForSend = reconciled
      }

      // `harness::send` carries `idempotency_key: messageId`, so the harness
      // appends the user message with the deterministic entry id
      // `e_idem_<messageId>`; using the same id here lets the
      // session::on-message-added snapshot reconcile this optimistic row in place.
      const trimmed = payload.text.trim()
      // `/compact` starts no turn (the harness runs it as a compaction), so
      // the row is flagged `command` and never marks the session working.
      // Text after the command is one-shot guidance for the summariser.
      // `/compact` is a command only in iii; another harness that takes it
      // gets it as its turn's message, like any prompt (H21).
      const compact = harnessSendRef.current.compact
        ? parseCompactCommand(trimmed)
        : null
      const isCompact = compact !== null
      if (isCompact && payload.attachments.length > 0) {
        await composerCleared()
        restoreDraft(payload)
        onAppendMessage(
          conversationId,
          makeSystemNotice(
            '/compact takes no files. Remove them, or write a message to send with them.',
            'warn',
          ),
        )
        return
      }
      // `/clear` goes out right before the message, so one that was turned
      // away until here leaves the chat waiting for the next.
      if (order.startsFresh) {
        await composerCleared()
        if (cannotClearRef.current) {
          // The chat moved to a harness that can't since.
          restoreDraft(payload)
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              `Nothing was sent, because it was to start a fresh session. ${cannotClearRef.current} Send it again to go on in this one.`,
              'warn',
            ),
          )
          // Used up: the next message is not to start one.
          await order.start(async () => {})
          return
        }
        try {
          await order.start(async () => {
            if ((stops.get(conversationId) ?? 0) !== stopsBefore) {
              // Stopped while it waited for the messages before it.
              return false
            }
            // Nothing to put away: the session is fresh as it is.
            if (
              conversation.hydrated &&
              !saidSinceFresh(messagesRef.current) &&
              queuedStripRef.current.length === 0
            ) {
              return
            }
            const key = `${messageId}_clear`
            const id = predictedUserEntryId(key)
            // A Stop meanwhile names it, and the harness holds it.
            const answered = beginSend(conversationId, id)
            const queued = await backend
              .clearSession?.(sessionId, key)
              .finally(answered)
            if (!queued) return
            if (
              stopAndHold ||
              (stops.get(conversationId) ?? 0) === stopsBefore
            ) {
              setServerQueued((rows) => [
                ...rows.filter((row) => row.id !== id),
                {
                  id,
                  text: CLEAR_COMMAND,
                  queuedAt: Date.now(),
                  canHold: true,
                },
              ])
              return
            }
            // A Stop came before the row was there for it to take back.
            const removed = await backend
              .removeQueued?.(conversationId, id)
              .catch(() => true)
            return !removed
          })
          if (stopped()) return
        } catch (err) {
          restoreDraft(payload)
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              `Nothing was sent, because no fresh session could start. ${errText(err)}`,
              'warn',
            ),
          )
          return
        }
      }
      const userMsg: UserMessage = {
        id: predictedUserEntryId(messageId),
        role: 'user',
        content: payload.text,
        attachments:
          payload.attachments.length > 0 ? payload.attachments : undefined,
        createdAt: Date.now(),
        ...(isCompact ? { command: true } : {}),
      }

      // Mid-stream sends are queued by the harness (MOT-3837): the message
      // waits above the composer instead of rendering mid-transcript, and pops
      // into the chat when its drained row arrives via session events.
      // `/compact` waits with them, and what is sent after it waits for it.
      const willQueue =
        (isStreaming || serverWorking) && Boolean(backend.queueMessage)

      // The send failed. Puts the message back in the composer and says why
      // (`notice`), unless the harness has it after all (`false`): offered
      // again, it would go out twice. One a Stop took back meanwhile is
      // there already.
      const notSent = async (notice: string) => {
        const arrived = await backend.hasMessage?.(sessionId, userMsg.id)
        if (arrived) return false
        if (backInComposer.has(userMsg.id)) {
          isBack()
          return true
        }
        const unsure = Boolean(backend.hasMessage) && arrived === undefined
        conversationsCtx?.settleUnsentMessage(conversationId, userMsg.id, {
          keepRow: unsure,
        })
        const copy = restoreDraft(payload)
        if (unsure && copy) {
          rememberUnsure({ ...copy, id: userMsg.id })
        } else {
          backInComposer.add(userMsg.id)
        }
        const content = unsure
          ? `${notice}. It may have arrived: look before you send it again.`
          : notice
        onAppendMessage(conversationId, makeSystemNotice(content, 'error'))
        announcer.announceAssertive(content)
        return true
      }

      // An agent selection resolves server-side (options.agent) and supplies
      // prompt + skills itself; suppressing the client-side selection also
      // covers pre-upgrade drafts whose persisted namedBody would otherwise
      // collide with the agent field.
      const agentId = conversation.agentProfile
        ? turnEstablished || willQueue
          ? undefined
          : conversation.agentProfile.id
        : agentIdForSend(effectiveSystemPrompt, {
            turnEstablished,
            willQueue,
          })
      const systemPrompt = agentId
        ? null
        : selectionForSend(effectiveSystemPrompt, turnEstablished)
      const skills = agentId
        ? undefined
        : skillSelectionForSend(conversation.skills, {
            turnEstablished,
            willQueue,
          })

      if (!willQueue) {
        bindComposerHandoff(userMsg.id)
        onAppendMessage(conversationId, userMsg)
        markQuoteSent()
      }

      // Mid-stream send (MOT-3837): a turn is already streaming, so the
      // harness queues the message and delivers it when the stream ends. No
      // second stream loop — the live one keeps rendering. The draft chip
      // above the composer stands in until the drained row (same predicted
      // entry id) arrives via session events and pops it into the chat.
      const queueDraft = async (
        draft: UserMessage,
        send: () => Promise<unknown>,
      ) => {
        setQueuedDrafts((drafts) => [...drafts, draft])
        setPendingQueueIds((ids) => new Set(ids).add(userMsg.id))
        const answered = beginSend(conversationId, userMsg.id)
        try {
          const noted = kept.out()
          if (noted) await noted
          // What is held goes on with it.
          const picking = repickSettledRef.current()
          if (picking) await picking
          // A Stop pressed meanwhile did not find it in the queue.
          if (stopped()) {
            // An older harness's Stop would take it for delivered.
            backInComposer.add(userMsg.id)
            conversationsCtx?.settleUnsentMessage(conversationId, userMsg.id, {
              keepRow: false,
            })
            setQueuedDrafts((drafts) =>
              drafts.filter((d) => d.id !== userMsg.id),
            )
            return
          }
          const queued = send()
          handedOver()
          await queued
          kept.done()
          order.arrived()
          markQuoteSent()
          if (payload.before) {
            await keepPlace(conversationId, userMsg.id, payload.before)
          }
        } catch (err) {
          if (await notSent(`could not queue the message — ${errText(err)}`)) {
            setQueuedDrafts((drafts) =>
              drafts.filter((d) => d.id !== userMsg.id),
            )
          } else {
            markQuoteSent()
            onAppendMessage(
              conversationId,
              makeSystemNotice(
                `your message arrived, but the harness reported an error — ${errText(err)}`,
                'warn',
              ),
            )
          }
        } finally {
          answered()
          setPendingQueueIds((ids) => {
            if (!ids.has(userMsg.id)) return ids
            const next = new Set(ids)
            next.delete(userMsg.id)
            return next
          })
        }
      }

      if (compact) {
        // A server-backed session sends the command through `harness::send`:
        // the harness keeps it as a `command` row under this row's entry id
        // (so this row and the harness's are one, live or re-read), and
        // every client watching the session sees the compaction start (a
        // notice, and "compacting context" on the status line) and end (the
        // marker, or a notice saying why not). One sent while another runs
        // gets a `busy` notice under this row's id instead. Nothing here
        // waits on the summariser.
        if (backend.sendCompactCommand) {
          const { sendCompactCommand } = backend
          const sendIt = () =>
            sendCompactCommand(
              sessionId,
              model,
              // The harness knows the command in lower case only.
              trimmed.replace(/^\S+/, COMPACT_COMMAND),
              messageId,
            )
          // It takes no files, here or in the queue.
          if (willQueue) {
            // Also a Stop pressed while this send was prepared.
            if (stopped()) return
            await queueDraft({ ...userMsg, attachments: undefined }, sendIt)
            return
          }
          try {
            const noted = kept.out()
            if (noted) await noted
            const { queued } = await sendIt()
            kept.done()
            // The agent works after all: it stands in the queue, not in the chat.
            if (queued) {
              conversationsCtx?.settleUnsentMessage(
                conversationId,
                userMsg.id,
                { keepRow: false },
              )
            }
          } catch (err) {
            await notSent(`compact failed: ${errText(err)}`)
          }
          return
        }
        if (!backend.compactSession) {
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              '/compact not supported by this backend.',
              'error',
            ),
          )
          return
        }
        const pendingId = uid()
        onAppendMessage(conversationId, {
          id: pendingId,
          role: 'system',
          content: 'compacting session',
          tone: 'info',
          createdAt: Date.now(),
        })
        setIsStreaming(true)
        handedOver()
        try {
          const result = await backend.compactSession(
            sessionId,
            model,
            contextWindow,
            compact.instructions,
          )
          if (result.status === 'ok') {
            const marker: SystemMessage = {
              id: uid(),
              role: 'system',
              kind: 'compaction',
              content: formatCompactResult(result),
              tone: 'info',
              summaryText: result.summaryText,
              tokensBefore: result.tokensBefore,
              createdAt: Date.now(),
            }
            onCompactConversation(conversationId, marker)
          } else {
            onPatchMessage(conversationId, pendingId, {
              content: formatCompactResult(result),
              tone: compactResultTone(result),
            })
          }
        } catch (err) {
          onPatchMessage(conversationId, pendingId, {
            content: `compact failed: ${err instanceof Error ? err.message : String(err)}`,
            tone: 'error',
          })
        } finally {
          setIsStreaming(false)
        }
        return
      }

      // Expand `#file(path:from-to)` line windows into attachment blocks
      // (real backend with a working dir only). A whole-file or folder
      // mention is a reference: the token stays in the text and the agent
      // reads it on demand. Failures never block the send — a failed window
      // becomes a placeholder block plus a warn notice.
      let attachedBlocks: string[] | undefined
      const workingDir = workingDirForSend
      const mentionPaths =
        backend.id === 'real' && workingDir
          ? parseFileMentions(payload.text)
          : []
      if (workingDir && mentionPaths.length > 0) {
        const expanded = await expandFileMentions(workingDir, mentionPaths)
        attachedBlocks = expanded.blocks
        if (expanded.attachments.length > 0 && !willQueue) {
          onPatchMessage(conversationId, userMsg.id, {
            attachments: [
              ...(userMsg.attachments ?? []),
              ...expanded.attachments.map((a) => ({
                id: `mention-${a.path}`,
                name: a.path,
                size: a.size,
                type: 'text/x-file-mention',
              })),
            ],
          })
        }
        for (const failure of expanded.failures) {
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              `could not attach ${failure.path} — ${failure.reason}`,
              'warn',
            ),
          )
        }
      }

      // Attachments are not text. A PDF or an office document read as bytes
      // reaches the model as noise, and an image reaches it as nothing at all,
      // so each kind is expanded on this machine first: documents into
      // `<attached-file …>` markdown blocks, pictures into image content
      // blocks. Failures never block the send — an unreadable attachment
      // becomes a placeholder block plus a warn notice, so the model knows it
      // was handed something that could not be read.
      let attachedImages: HarnessImageBlock[] | undefined
      let attachedFiles: FileBlock[] | undefined
      if (
        backend.id === 'real' &&
        hasStorableAttachments(payload.attachments)
      ) {
        // The originals are stored before anything is derived from them.
        // Every kind goes — the expansion below keeps only what a model can
        // read, and the file a person may want back is exactly the one it
        // could not. The `file` blocks this yields ADD to the expansions on
        // the message; the harness strips them before the model sees it. A
        // store failure is a notice, never a blocked send.
        // The bubble is already in the transcript; until the turn starts it
        // says what the send is doing — storing each file, then reading them
        // for the model — so a slow upload never reads as a dropped message.
        // A queued send has no bubble yet (its draft chip stands in).
        const newIds = payload.attachments
          .filter((a) => a.file && !a.attachmentId)
          .map((a) => a.id)
        const showUpload = (upload: MessagePatch['upload']) => {
          if (!willQueue) onPatchMessage(conversationId, userMsg.id, { upload })
        }
        let uploadSettled = false
        try {
          const stored = await uploadAttachments(
            sessionId,
            payload.attachments,
            undefined,
            ({ done, total }) =>
              showUpload({
                phase: 'uploading',
                done,
                total,
                pendingIds: newIds.slice(done),
              }),
          )
          showUpload({
            phase: 'reading',
            done: newIds.length,
            total: newIds.length,
          })
          if (stored.blocks.length > 0) attachedFiles = stored.blocks
          for (const failure of stored.failures) {
            onAppendMessage(
              conversationId,
              makeSystemNotice(
                `could not store ${failure.name} — ${failure.reason}`,
                'warn',
              ),
            )
          }
          // The stored ids go onto the chips BEFORE the expansion so a picture's
          // inline image block names its original. That link is what lets a
          // later transcript read leave the bytes out and fetch them when the
          // chip scrolls into view, instead of pulling every past screenshot
          // on open.
          const expanded = await expandAttachments(
            linkStoredAttachments(payload.attachments, stored.uploaded),
            {
              vision: visionRef.current.supports,
              model: visionRef.current.model,
            },
          )
          if (expanded.blocks.length > 0) {
            attachedBlocks = [...(attachedBlocks ?? []), ...expanded.blocks]
          }
          if (expanded.images.length > 0) attachedImages = expanded.images
          // Drop the source bytes and relabel the chip with what the expansion
          // made of each attachment. The relabel runs before the model is called,
          // so it never shows up as a function call — without it a person has no
          // way to tell the document was read at all.
          //
          // The `file` removal is NOT conditional on anything having been read:
          // an attachment that failed, or an image refused for a model that
          // cannot see, has finished its job too, and keeping its bytes would
          // hold the whole file in memory for as long as the conversation stays
          // open. Only the label depends on a matching entry.
          //
          // The stored id rides along on the same patch: it is what lets the
          // chip hand the original back out once the bytes are gone from here.
          if (!willQueue) {
            const byId = new Map(expanded.read.map((r) => [r.id, r.label]))
            const storedById = new Map(stored.uploaded.map((u) => [u.id, u]))
            onPatchMessage(conversationId, userMsg.id, {
              attachments: (userMsg.attachments ?? []).map(({ file, ...a }) => {
                void file
                const kept = storedById.get(a.id)
                return {
                  ...a,
                  name: byId.get(a.id) ?? kept?.name ?? a.name,
                  ...(kept ? { attachmentId: kept.attachmentId } : {}),
                }
              }),
              upload: undefined,
            })
            uploadSettled = true
          }
          for (const failure of expanded.failures) {
            onAppendMessage(
              conversationId,
              makeSystemNotice(
                `could not read ${failure.name} — ${failure.reason}`,
                'warn',
              ),
            )
          }
        } finally {
          if (!uploadSettled) showUpload(undefined)
        }
      }

      // Every `/skill:<id>` the palette offered expands here, wherever it
      // sits in the text: each resolved body rides as another attachment
      // block while the typed text (commands + prose) stays the user
      // message. Slash-prefixed prose never resolves (the expander is gated
      // on the palette's fetched entries).
      const slashExpansions =
        backend.id === 'real'
          ? await expandSlashInvocations(
              trimmed,
              // A fresh session has not read any yet, also while its
              // `/clear` still waits in the queue.
              order.startsFresh ||
                queuedStripRef.current.some((row) => isClearCommand(row.text))
                ? undefined
                : loadedSkillIds(messagesRef.current),
            )
          : []
      const slashChips: Attachment[] = []
      for (const expansion of slashExpansions) {
        if (expansion.status === 'attached') {
          attachedBlocks = [...(attachedBlocks ?? []), expansion.block]
          slashChips.push(slashChip(expansion.inv, expansion.block.length))
        } else {
          onAppendMessage(
            conversationId,
            makeSystemNotice(
              `could not attach ${expansion.command} — sending the message as typed`,
              'warn',
            ),
          )
        }
      }
      // The bodies travel as blocks, never as visible text — show the same
      // chips the hydrated transcript will collapse the blocks into.
      if (slashChips.length > 0 && !willQueue) {
        onPatchMessage(conversationId, userMsg.id, {
          attachments: [...(userMsg.attachments ?? []), ...slashChips],
        })
      }

      if (willQueue && backend.queueMessage) {
        const { queueMessage } = backend
        // Also a Stop pressed while this send was prepared.
        if (stopped()) return
        const afterTurn =
          canJoinRef.current && waitsForTurn(loadFollowUp(), payload.opposite)
        if (afterTurn) afterTurnRef.current.add(userMsg.id)
        await queueDraft(userMsg, () =>
          queueMessage(payload.text || '(attachments only)', model, {
            sessionId,
            messageId,
            thinkingLevel,
            speed: sendSpeed,
            systemPrompt,
            skills,
            ...(agentId ? { agent: agentId } : {}),
            ...(harnessSendRef.current.harness
              ? { harness: harnessSendRef.current.harness }
              : {}),
            workingDir: workingDirForSend,
            approvalGateAvailable: approvalEnabled,
            ...(afterTurn ? { afterTurn: true } : {}),
            ...(sideLocked ? { sideChatLocked: true } : {}),
            ...(attachedBlocks && attachedBlocks.length > 0
              ? { attachedBlocks }
              : {}),
            ...(attachedImages && attachedImages.length > 0
              ? { attachedImages }
              : {}),
            ...(attachedFiles && attachedFiles.length > 0
              ? { attachedFiles }
              : {}),
          }),
        )
        return
      }

      const controller = new AbortController()
      abortRef.current = controller
      setIsStreaming(true)
      setDrainingQueue(false)
      stopSeenRef.current = false
      setTurnPhase('sending')

      let thoughtId: string | null = null
      let thoughtBuffer = ''
      let fcallId: string | null = null
      const fcallMap = new Map<string, string>()
      let assistantId: string | null = null
      let assistantBuffer = ''
      let streamEndedNormally = false

      try {
        const noted = kept.out()
        if (noted) await noted
        const picking = repickSettledRef.current()
        if (picking) await picking
        if (controller.signal.aborted) {
          conversationsCtx?.settleUnsentMessage(conversationId, userMsg.id, {
            keepRow: false,
          })
          restoreDraft(payload)
          onAppendMessage(conversationId, makeSystemNotice(pulledBackNotice(1)))
          return
        }
        // Not before the wait above: the next message would overtake this one.
        handedOver()
        for await (const event of backend.stream(
          payload.text || '(attachments only)',
          model,
          {
            signal: controller.signal,
            sessionId,
            messageId,
            thinkingLevel,
            speed: sendSpeed,
            systemPrompt,
            skills,
            ...(agentId ? { agent: agentId } : {}),
            ...(harnessSendRef.current.harness
              ? { harness: harnessSendRef.current.harness }
              : {}),
            workingDir: workingDirForSend,
            approvalGateAvailable: approvalEnabled,
            ...(sideLocked ? { sideChatLocked: true } : {}),
            approvalSessionMatcher,
            approvalEventsExternallyManaged: true,
            onSendFailed: (error) =>
              void notSent(`could not send the message — ${error.message}`),
            ...(attachedBlocks && attachedBlocks.length > 0
              ? { attachedBlocks }
              : {}),
            ...(attachedImages && attachedImages.length > 0
              ? { attachedImages }
              : {}),
            ...(attachedFiles && attachedFiles.length > 0
              ? { attachedFiles }
              : {}),
          },
        )) {
          switch (event.kind) {
            case 'thought-start': {
              const msg: ThoughtMessage = {
                id: uid(),
                role: 'thought',
                content: '',
                durationMs: 0,
                streaming: true,
                createdAt: Date.now(),
              }
              thoughtId = msg.id
              thoughtBuffer = ''
              onAppendMessage(conversationId, msg)
              break
            }
            case 'thought-token': {
              if (!thoughtId) break
              thoughtBuffer += event.token
              onPatchMessage(conversationId, thoughtId, {
                content: thoughtBuffer,
              })
              break
            }
            case 'thought-end': {
              if (!thoughtId) break
              onPatchMessage(conversationId, thoughtId, {
                streaming: false,
                durationMs: event.durationMs,
              })
              break
            }
            case 'fcall-start': {
              if (event.functionCallId) {
                // Dedupe against rows created earlier in this stream AND
                // rows the session-events reconciler derived from the
                // assistant entry's function_call blocks.
                const existing =
                  [...fcallMap.entries()].find(
                    ([, fcid]) => fcid === event.functionCallId,
                  )?.[0] ??
                  messagesRef.current.find(
                    (m) =>
                      m.role === 'function-call' &&
                      m.functionCallId === event.functionCallId,
                  )?.id
                if (existing) {
                  onPatchMessage(conversationId, existing, (row) => ({
                    pendingApproval: event.pendingApproval,
                    running: !event.pendingApproval,
                    ...(event.pendingApproval
                      ? heldCall(event, row as FunctionCallMessage)
                      : {}),
                    functionCallId: event.functionCallId,
                    sessionId: event.sessionId,
                    namespace: event.namespace,
                    filesystemAccess: event.filesystemAccess,
                    pendingAt: event.pendingAt,
                  }))
                  fcallId = existing
                  break
                }
              }
              if (assistantId) {
                onPatchMessage(conversationId, assistantId, {
                  streaming: false,
                })
                assistantId = null
                assistantBuffer = ''
              }
              const msg: FunctionCallMessage = {
                id: uid(),
                role: 'function-call',
                functionId: event.functionId,
                input: event.input,
                inputExcerpt: event.pendingApproval,
                running: !event.pendingApproval,
                pendingApproval: event.pendingApproval,
                functionCallId: event.functionCallId,
                sessionId: event.sessionId,
                namespace: event.namespace,
                filesystemAccess: event.filesystemAccess,
                pendingAt: event.pendingAt,
                createdAt: Date.now(),
              }
              fcallId = msg.id
              if (event.functionCallId)
                fcallMap.set(msg.id, event.functionCallId)
              onAppendMessage(conversationId, msg)
              break
            }
            case 'fcall-end': {
              // Prefer targeting by functionCallId (parallel batches end out
              // of order; the row may also be an entry-derived segment).
              const targetId: string | null = event.functionCallId
                ? ([...fcallMap.entries()].find(
                    ([, fcid]) => fcid === event.functionCallId,
                  )?.[0] ??
                  messagesRef.current.find(
                    (m) =>
                      m.role === 'function-call' &&
                      m.functionCallId === event.functionCallId,
                  )?.id ??
                  null)
                : fcallId
              if (!targetId) break
              onPatchMessage(conversationId, targetId, {
                output: event.output,
                durationMs: event.durationMs,
                running: false,
                pendingApproval: false,
              })
              fcallMap.delete(targetId)
              if (targetId === fcallId) fcallId = null
              break
            }
            case 'fcall-approval-cleared': {
              const clearedId =
                [...fcallMap.entries()].find(
                  ([, fcid]) => fcid === event.functionCallId,
                )?.[0] ??
                messagesRef.current.find(
                  (m) =>
                    m.role === 'function-call' &&
                    m.functionCallId === event.functionCallId,
                )?.id
              if (clearedId) {
                const cleared = messagesRef.current.find(
                  (m): m is FunctionCallMessage =>
                    m.id === clearedId && m.role === 'function-call',
                )
                onPatchMessage(conversationId, clearedId, {
                  pendingApproval: false,
                  // Allowed calls execute now; their result pairs in from
                  // the transcript and flips running back off. A release
                  // that arrives after that result must not flip it on.
                  ...(event.running && !(cleared && isCallSettled(cleared))
                    ? { running: true }
                    : {}),
                })
              }
              break
            }
            case 'assistant-token': {
              if (!assistantId) {
                const msg: AssistantMessage = {
                  id: uid(),
                  role: 'assistant',
                  content: '',
                  model,
                  streaming: true,
                  createdAt: Date.now(),
                }
                assistantId = msg.id
                assistantBuffer = ''
                onAppendMessage(conversationId, msg)
              }
              assistantBuffer += event.token
              onPatchMessage(conversationId, assistantId, {
                content: assistantBuffer,
              })
              break
            }
            case 'assistant-end': {
              if (assistantId) {
                onPatchMessage(conversationId, assistantId, {
                  streaming: false,
                })
              }
              setIsStreaming(false)
              setTurnPhase(null)
              assistantId = null
              assistantBuffer = ''
              break
            }
            case 'compaction': {
              const compactionContent =
                event.mode === 'sync'
                  ? `compacted ${event.tokensBefore.toLocaleString()} tokens before continuing`
                  : `compacted ${event.tokensBefore.toLocaleString()} tokens (background)`
              const marker: SystemMessage = {
                id: uid(),
                role: 'system',
                kind: 'compaction',
                content: compactionContent,
                tone: 'info',
                summaryText: event.summaryText,
                tokensBefore: event.tokensBefore,
                createdAt: Date.now(),
              }
              onAppendMessage(conversationId, marker)
              announcer.announce(compactionContent)
              break
            }
            case 'turn-status': {
              order.arrived()
              // The harness has the message. Any turn of the chat can have started.
              if (event.phase !== 'started') kept.done()
              // `queued` renders in the queued-messages strip, not the waiting indicator.
              setTurnPhase(event.phase === 'queued' ? null : event.phase)
              if (event.phase === 'queued' || event.phase === 'accepted') {
                void keepPlace(conversationId, userMsg.id, payload.before ?? [])
              }
              // The harness resolved a `lowest` request: show what it chose,
              // and later turns send it like any picked effort.
              if (event.reasoningEffort) {
                handleThinkingLevelChange(event.reasoningEffort)
              }
              break
            }
            case 'stop-reason': {
              // The chat moved to another harness: its notice replaces the failure card.
              if (event.code === 'harness_mismatch') {
                // Nothing was stored: the text goes back so it can be sent again.
                restoreDraft(payload)
                void harnessSwitch.followMove(event.message ?? '')
                break
              }
              // The reader stopped this turn themselves: the composer already
              // said so by returning to Send, and a card restating it under
              // the partial reply is noise.
              if (event.reason === 'aborted' && stopSeenRef.current) break
              if (
                event.message?.startsWith(KICKOFF_FAILED_PREFIX) &&
                (await notSent(
                  `could not send the message${event.message.slice(KICKOFF_FAILED_PREFIX.length)}`,
                ))
              ) {
                break
              }
              let noticeContent = formatStopReason(event.reason, event.message)
              if (event.partialResultAvailable) {
                noticeContent +=
                  ' Partial output above was preserved and may be incomplete.'
              }
              // A failed turn renders as the diagnosis card even before the
              // transcript's structured record lands; the summary is all the
              // live event carries, so the card classifies from that.
              const failed = event.reason === 'error'
              const notice: SystemMessage = {
                id: event.entryId ?? uid(),
                role: 'system',
                kind: failed ? 'turn-failure' : 'notice',
                content: noticeContent,
                tone: failed ? 'error' : 'warn',
                ...(failed
                  ? {
                      failure: {
                        ...(event.message ? { summary: event.message } : {}),
                        ...(event.partialResultAvailable
                          ? { partialResultAvailable: true }
                          : {}),
                      },
                    }
                  : {}),
                // The transcript owns the authoritative lifecycle notice under
                // this id. Event delivery is unordered, so a late live
                // fallback may fill a gap but must not overwrite that record.
                provisional: true,
                createdAt: Date.now(),
              }
              onAppendMessage(conversationId, notice)
              if (event.reason === 'error') {
                announcer.announceAssertive(noticeContent)
              } else {
                announcer.announce(noticeContent)
              }
              break
            }
          }
          if (
            event.kind === 'fcall-start' ||
            event.kind === 'assistant-token' ||
            event.kind === 'thought-start'
          ) {
            setIsStreaming(true)
            // Content arrived — the pre-content phase line is over.
            setTurnPhase(null)
          }
        }
        // NOTE: an aborted generator also exits the loop without throwing;
        // the stop/rescue cases are filtered below via stopSeenRef and the
        // strip emptying when the session leaves `working`.
        streamEndedNormally = true
      } catch (err) {
        if (!isAbortError(err)) {
          console.warn('[chat] stream errored', err)
          // A dead send must never be silent: without this notice the user
          // sees only their message and an eternal waiting indicator.
          const detail = err instanceof Error ? err.message : String(err)
          const answered = assistantId || thoughtId || fcallId
          if (
            !answered &&
            (await notSent(`could not send the message — ${detail}`))
          )
            return
          const noticeContent = `send failed — ${detail}`
          const notice: SystemMessage = {
            id: uid(),
            role: 'system',
            kind: 'turn-failure',
            content: noticeContent,
            tone: 'error',
            failure: { summary: 'The message could not be sent.' },
            technicalDetails: { code: SEND_FAILED_CODE, detail },
            createdAt: Date.now(),
          }
          onAppendMessage(conversationId, notice)
          announcer.announceAssertive(noticeContent)
        }
      } finally {
        if (thoughtId) {
          onPatchMessage(conversationId, thoughtId, { streaming: false })
        }
        if (fcallId) {
          onPatchMessage(conversationId, fcallId, { running: false })
        }
        if (assistantId) {
          onPatchMessage(conversationId, assistantId, { streaming: false })
        }
        setIsStreaming(false)
        setTurnPhase(null)
        // Turn finished cleanly with messages still parked: the harness is
        // delivering them now — flip the strip's rows to `delivering…`.
        if (
          streamEndedNormally &&
          !stopSeenRef.current &&
          queuedStripCountRef.current > 0
        ) {
          setDrainingQueue(true)
        }
        abortRef.current = null
      }
    },
    [
      imported,
      conversationsCtx,
      putDraftBack,
      conversation.id,
      conversation.agentProfile,
      conversation.hydrated,
      conversation.model,
      conversation.skills,
      conversation.workingDir,
      effectiveModel,
      thinkingLevel,
      sendSpeed,
      handleThinkingLevelChange,
      effectiveSystemPrompt,
      sessionId,
      contextWindow,
      backend,
      approvalEnabled,
      approvalSessionMatcher,
      announcer,
      ensureSession,
      isStreaming,
      serverWorking,
      onAppendMessage,
      onPatchMessage,
      onCompactConversation,
      reconcileWorkingDir,
      workingDirEnabled,
      markQuoteSent,
      sideLocked,
      sideLockedModel,
      harnessSwitch.followMove,
      keepPlace,
      setServerQueued,
      stopAndHold,
      beginFirstSend,
      conversation.draft,
    ],
  )
  const submitOne = useCallback(
    async (payload: ComposerSubmitPayload, order: SendInOrder) => {
      const conversationId = conversation.id
      const messageId = newMessageId()
      // The composer is empty from here on, and files can upload for long: a reload
      // meanwhile brings the message back.
      const id = predictedUserEntryId(messageId)
      const quote = sendingQuoteRef.current?.prefix
      const lead = quote && payload.text.startsWith(quote) ? quote.length : 0
      const kept = keepMessage({
        id,
        conversationId,
        text: payload.text.slice(lead),
        attachments: shiftOffsets(payload.attachments, -lead),
        newChat: isNewChat,
      })
      let back = false
      const isBack = () => {
        if (back || !kept.open) return
        back = true
        void cameBack(conversationId, kept, (onWords) =>
          saveDraftWhole(conversationId, onWords),
        )
      }
      try {
        await sendKept(payload, messageId, kept, isBack, order)
      } finally {
        if (!back && kept.open) {
          void askWhetherArrived(
            kept,
            async () => await backend.hasMessage?.(conversationId, id),
          )
        }
      }
    },
    [sendKept, conversation.id, isNewChat, backend, saveDraftWhole],
  )
  const submit = useCallback(
    (payload: ComposerSubmitPayload) => {
      // Also for a send that is refused: its message comes back into this chat.
      onUsed?.()
      const compacts =
        harnessSendRef.current.compact &&
        parseCompactCommand(payload.text.trim()) !== null
      // One that waited in the queue before goes back to its place there.
      const isAsked = payload.before === undefined && !compacts
      return sendInOrder(conversation.id, isAsked, (order) =>
        submitOne(payload, order),
      )
    },
    [submitOne, conversation.id, onUsed],
  )
  useKeptEdit({
    conversationId:
      backend.id === 'real' && !isNewChat && conversation.hydrated !== false
        ? conversation.id
        : null,
    listQueued: backend.listQueued,
    removeQueued: heldQueue.takeOut,
    // Not into another message that is being changed.
    editable: browsedQueuedId === null ? queuedForEdit : NOTHING_TO_EDIT,
    saveDraft: saveDraftWhole,
    open: (id, edit, editor) => {
      keepEdit(conversation.id, id, { ...edit, editor: editorId })
      // A tab that was closed had it open, and says no more that it is done: this one
      // takes its place.
      if (editor && editor !== editorId && holdQueued && backendHold) {
        void holdQueued(conversation.id, id, true)
          .then(() => backendHold(conversation.id, id, false, editor))
          .catch(() => {})
      }
      setEditQueuedRequest((last) => ({
        id,
        nonce: (last?.nonce ?? 0) + 1,
        edit,
      }))
    },
    keepAsDraft: (id, edit, unsure, wordsSaved) => {
      // The draft can have some of it: the page went away while it was being saved.
      const missing = missingFromDraft(
        { id: 'edit', ...edit },
        {
          text: conversationsCtx?.getDraftText(id) ?? '',
          attachments: conversationsCtx?.getDraftAttachments(id) ?? [],
        },
        wordsSaved,
      )
      if (missing) keepQueuedAsDraft(id, missing, unsure ? 'unsure' : 'edit')
      else if (unsure)
        onAppendMessage(id, makeSystemNotice(EDIT_UNSURE, 'warn'))
    },
  })
  useKeptMessages({
    conversationId:
      backend.id === 'real' &&
      conversationsCtx &&
      (isNewChat || conversation.hydrated !== false)
        ? conversation.id
        : null,
    isNew: isNewChat,
    isThere: (id) =>
      conversationsCtx?.conversationRecords.some((c) => c.id === id) === true,
    hasMessage: backend.hasMessage,
    draft: (id) => ({
      text: conversationsCtx?.getDraftText(id) ?? '',
      attachments: conversationsCtx?.getDraftAttachments(id) ?? [],
    }),
    putBack: (id, copy) => {
      putBack(id, [copy])
      refillComposers(id)
    },
    clearDraft: (id) => {
      conversationsCtx?.setDraftText(id, '')
      conversationsCtx?.setDraftAttachments(id, [], { reason: 'submit' })
      refillComposers(id)
    },
    saveDraft: saveDraftWhole,
    tell: (id, copy, unsure, lostFiles) => {
      if (unsure) rememberUnsure(copy)
      // A chat with nothing in it stays that way, unless there is something to do.
      if (isNewChat && lostFiles.length === 0) return
      onAppendMessage(id, {
        ...makeSystemNotice(
          [
            unsure
              ? 'The page was closed while your message was being sent. It is back in the composer, but it may have arrived: look before you send it again.'
              : 'The page was closed before your message was sent. It is back in the composer.',
            ...(lostFiles.length > 0
              ? [`Attach again: ${lostFiles.join(', ')}.`]
              : []),
          ].join(' '),
          'warn',
        ),
        ...(lostFiles.length > 0 ? { namesFiles: true } : {}),
      })
    },
  })

  // Includes session creation, attachment preparation/uploads, queue sends
  // and /compact, before any server working/streaming event can arrive.
  // A side chat's pending quote goes out ahead of the question, in the
  // blockquote its transcript later shows as a card.
  const sideQuote = side?.quote ?? null
  // What a command was asked for may take a moment: then the chat is sent to
  // as it is by then.
  const submitRef = useRef(submit)
  submitRef.current = submit
  const onQuoteSent = side?.onQuoteSent
  // A command took the words of a chat that was never sent, so no send will let
  // go of them. What the composer holds by now stays: typed since, or given back.
  const letTakenDraftGo = useCallback(() => {
    if (!conversationsCtx) return
    const id = conversation.id
    conversationsCtx.endFirstSend?.(id)
    conversationsCtx.setDraftText(id, conversationsCtx.getDraftText(id) ?? '')
    conversationsCtx.setDraftAttachments(
      id,
      conversationsCtx.getDraftAttachments(id) ?? [],
    )
  }, [conversationsCtx, conversation.id])
  const submitWithQuote = useCallback(
    async (payload: ComposerSubmitPayload) => {
      const stopsBefore = stops.get(conversation.id) ?? 0
      const message = messageRef.current?.trim() === payload.text
      messageRef.current = null
      // As in `submit`, and before a command is looked up: the composer empties
      // itself meanwhile, and a reload must still find the words.
      if (conversation.draft) beginFirstSend?.(conversation.id)
      const command = message ? null : runChatCommandRef.current(payload)
      if (command) {
        if (await command) {
          if (conversation.draft) letTakenDraftGo()
          return
        }
        // A Stop while it was looked up holds this back too.
        if ((stops.get(conversation.id) ?? 0) !== stopsBefore) {
          await composerCleared()
          putDraftBack(payload)
          onAppendMessage(
            conversation.id,
            makeSystemNotice(pulledBackNotice(1)),
          )
          return
        }
      }
      if (!sideQuote) return submitRef.current(payload)
      const prefix = sideChatQuote(sideQuote.text, sideQuote.full)
      sendingQuoteRef.current = {
        prefix,
        sent: () => onQuoteSent?.(sideQuote),
      }
      try {
        // The chips' places were measured in the question alone.
        await submitRef.current({
          ...payload,
          text: prefix + payload.text,
          attachments: shiftOffsets(payload.attachments, prefix.length),
        })
      } finally {
        // Blocked, turned away or failed before it went out: the quote stays.
        sendingQuoteRef.current = null
      }
    },
    [
      sideQuote,
      onQuoteSent,
      conversation.id,
      conversation.draft,
      beginFirstSend,
      letTakenDraftGo,
      putDraftBack,
      onAppendMessage,
    ],
  )
  const handleSubmit = useMemo(
    () =>
      withScreenWakeLock(async (payload: ComposerSubmitPayload) => {
        let open = true
        const handedOver = () => {
          if (!open) return
          open = false
          setPreparing((count) => count - 1)
        }
        setPreparing((count) => count + 1)
        handedOverRef.current = handedOver
        try {
          await submitWithQuote(payload)
        } finally {
          handedOver()
        }
      }),
    [submitWithQuote],
  )
  const tellNotSent = useCallback(
    (why: HeldDropReason) => {
      const text =
        why === 'replaced'
          ? 'Your message was not sent, because its box was replaced first. It is kept as your draft.'
          : `${
              why === 'failed'
                ? 'the switch did not happen'
                : 'the chat cannot send right now'
            }, so your message was not sent. It is still in the composer.`
      onAppendMessage(conversation.id, makeSystemNotice(text, 'warn'))
      announcer.announceAssertive(text)
    },
    [onAppendMessage, conversation.id, announcer],
  )

  // An untouched original going back to the queue is not a new ask: a side
  // chat's pending quote stays for the next deliberate send.
  const resendOriginal = useMemo(() => withScreenWakeLock(submit), [submit])
  // Editing a queued message (`useQueuedEdits`) sends through here.
  sendQueuedEditRef.current = (payload, reason, id) => {
    const before = placesRef.current.get(id) ?? []
    placesRef.current.delete(id)
    void (reason === 'original' ? resendOriginal : handleSubmit)({
      ...payload,
      // It waits as it did, whatever the setting says by now.
      opposite: afterTurnRef.current.has(id) !== waitsForTurn(followUp),
      before,
    })
  }
  // How the side panel hands this chat's agent an instruction: sent now, or
  // put in this chat's draft (the composer remounts to pick it up). The
  // composer buses are global, so neither goes through them.
  // A chat that cannot send now (no model, setup missing) gets the text as
  // a draft instead, so the click is never silently lost; a draft adds to
  // what was already typed.
  const askAgent = useCallback(
    (text: string, send: boolean) => {
      if (send && !submitBlockedRef.current) {
        void handleSubmit({ text, attachments: [] })
        return
      }
      const typed = conversationsCtx?.getDraftText(conversation.id)?.trim()
      conversationsCtx?.setDraftText(
        conversation.id,
        typed ? `${typed}\n\n${text}` : text,
      )
      setComposerGeneration((generation) => generation + 1)
    },
    [handleSubmit, conversationsCtx, conversation.id],
  )

  const handleStop = useCallback(() => {
    if (readOnly) return
    // An Enter that waits is taken back, also one pressed after the first Stop.
    setHeldSendDrops((count) => count + 1)
    // So is a text of a page that waits beside the draft.
    const held = conversationsCtx ? heldSendsRef.current.splice(0) : []
    if (held.length > 0) {
      putBack(
        conversation.id,
        held.map((text, i) => ({ id: `held-${i}`, text })),
      )
      stopPutsTextBack()
      setComposerGeneration((generation) => generation + 1)
    }
    if (stopRequestedRef.current) return
    // One is enough: a second would stop what waits for the first.
    if (isStopGoingOut(conversation.id)) return
    stopRequestedRef.current = true
    stopSeenRef.current = true
    stops.set(conversation.id, (stops.get(conversation.id) ?? 0) + 1)
    setStopping(true)
    setStopRequested(true)
    setStopHolds(!!stopAndHold)
    abortRef.current?.abort()
    // A queued message the composer is releasing unchanged must not start
    // a turn after this Stop; it goes to the draft instead.
    queuedEdits.stopped()
    // Re-enable the button if the stop RPC fails while the server still
    // reports working — otherwise `stopping` never clears (the reset
    // effect waits on the indicator) and the user can't retry.
    const notStopped = () => {
      stopRequestedRef.current = false
      setStopping(false)
      setStopRequested(false)
    }
    const notHeld = () =>
      onAppendMessage(conversation.id, makeSystemNotice(QUEUE_NOT_HELD, 'warn'))
    // A message sent before the harness has the stop would be stopped with the rest.
    const stopServer = async () => {
      const stopped = stopAndHold
        ? stopAndHold(sessionId, openSends(conversation.id)).catch(notStopped)
        : backend.abortRun?.(sessionId).catch(notStopped)
      if (stopped) {
        // A reload before the harness has it would let the reply run on.
        holdReload(stopped)
        void stopped.then((held) => {
          if (held === false) notHeld()
        })
        await Promise.race([
          stopped,
          new Promise((resolve) => setTimeout(resolve, STOP_ANSWERS_MS)),
        ])
      }
      endStop(conversation.id)
    }
    // Stop means stop: what the person queued is not sent on its own after
    // it, so it comes back to the composer (`stop-queued`). It has to leave
    // the queue BEFORE the stop lands, or the cancelled turn drains it into
    // the chat as a message nothing will answer. What `stopAndHold` holds
    // stays: that leaves the messages of a client that shows no held ones.
    // It does not wait for a queue nobody has read.
    const removeQueued = backend.removeQueued
    // What is being removed is not taken back, but the stop waits until it is
    // out of the queue, for the same reason.
    const inStrip = stopPullBackRef.current.filter(
      (row) => !stopAndHold || !row.canHold,
    )
    const queued = inStrip.filter((row) => !removals.has(row.id))
    const removing = inStrip.flatMap((row) => removals.get(row.id) ?? [])
    const listQueued =
      stopAndHold || queueKnownRef.current ? undefined : backend.listQueued
    const own = new Set([
      ...queuedDraftsRef.current.map((d) => d.id),
      ...messagesRef.current.map((m) => m.id),
    ])
    const stays = serverQueuedRef.current.some(
      (row) =>
        !row.held &&
        row.plain === false &&
        !(stopAndHold && row.canHold) &&
        isPersonQueuedRow(row) &&
        !own.has(row.id),
    )
    // Else the reading below finds it.
    if (stays && !listQueued) notHeld()
    if (
      !removeQueued ||
      !conversationsCtx ||
      (inStrip.length === 0 && !listQueued)
    ) {
      beginStop(conversation.id)
      void stopServer()
      return
    }
    const conversationId = conversation.id
    // Asked while the connection is down, the queue would only time out.
    const online = Promise.resolve(backend.connected?.())
    const taking: typeof queued = []
    const takeBack = async (rows: typeof queued) => {
      await online
      // Saved first, then taken out: from there on they are in no queue, and
      // the page can go away at any moment. After an outage it reloads.
      taking.push(
        ...rows.filter(
          (row) =>
            !backInComposer.has(row.id) &&
            !unsureCopies.has(row.id) &&
            !isClearCommand(row.text),
        ),
      )
      if (rows.length > 0) {
        const { getDraftText, getDraftAttachments } = conversationsCtx
        await Promise.race([
          conversationsCtx.saveDraftNow(conversationId, {
            text: draftWithPulledBack(getDraftText(conversationId), taking),
            attachments: filesWithPulledBack(
              getDraftAttachments(conversationId),
              taking,
            ),
          }),
          new Promise((resolve) => setTimeout(resolve, STOP_SAVES_DRAFT_MS)),
        ])
      }
      return pullBackQueued(rows, (id) => removeQueued(conversationId, id))
    }
    // What the console does not know of, after an outage: read now, but Stop
    // does not wait long for it once it can go out itself. A message being
    // edited is the composer's.
    const known = [...inStrip, ...queuedDraftsRef.current].map((row) => row.id)
    const takeBackUnknown = async () => {
      await online
      const rows = await Promise.race([
        listQueued?.(conversationId).catch(() => undefined),
        new Promise<undefined>((resolve) =>
          setTimeout(resolve, STOP_READS_QUEUE_MS),
        ),
      ])
      if (!rows) {
        onAppendMessage(
          conversationId,
          makeSystemNotice(QUEUE_NOT_CHECKED, 'warn'),
        )
      }
      const seen = new Set([...known, ...messagesRef.current.map((m) => m.id)])
      const theirs = (rows ?? []).filter(
        (row) =>
          !row.held &&
          isPersonQueuedRow(row) &&
          !seen.has(row.id) &&
          !removals.has(row.id),
      )
      // The preview has the words alone: one with files would lose them here.
      const whole = theirs.filter((row) => row.plain !== false)
      if (whole.length < theirs.length) notHeld()
      return takeBack(whole)
    }
    // Out of the strip now: the indicator just went idle, and the end-of-turn
    // flush would show them in the chat as sent.
    const pulling = new Set(queued.map((row) => row.id))
    setQueuedDrafts((drafts) => drafts.filter((d) => !pulling.has(d.id)))
    // A message sent before the stop is out would be stopped with the rest.
    beginStop(conversationId)
    const isOut = Promise.all([
      takeBack(queued),
      ...(listQueued ? [takeBackUnknown()] : []),
    ])
      .then((parts) => {
        const outcome = {
          restored: parts.flatMap((part) => part.restored),
          kept: parts.flatMap((part) => part.kept),
          unsure: parts.flatMap((part) => part.unsure),
        }
        // `/clear` is no words of the person's: the chat waits for the next
        // message again instead.
        const isClear = (row: QueuedRow) => isClearCommand(row.text)
        if ([...outcome.restored, ...outcome.unsure].some(isClear)) {
          armFreshSession(conversationId)
        }
        const isBack = (row: QueuedRow) =>
          backInComposer.has(row.id) || isClear(row)
        const kept = outcome.kept.filter(
          (row) => !isBack(row) && !unsureCopies.has(row.id),
        )
        const back = [...outcome.restored, ...outcome.unsure].filter(
          (row) => !isBack(row),
        )
        const unsure = outcome.unsure.filter((row) => !isBack(row))
        let typed = conversationsCtx.getDraftText(conversationId) ?? ''
        const attached = [
          ...(conversationsCtx.getDraftAttachments(conversationId) ?? []),
        ]
        const restored: typeof back = []
        // Last those with a copy, which can also stand in another row: the
        // same words, sent again.
        for (const row of [
          ...back.filter((r) => !unsureCopies.has(r.id)),
          ...back.filter((r) => unsureCopies.has(r.id)),
        ]) {
          const copy = unsureCopies.get(row.id)
          // It may still wait in the queue: the next Stop finds it there.
          if (!copy && unsure.includes(row)) rememberUnsure(row)
          const missing = copy
            ? missingFromComposer(copy, typed, attached)
            : row
          if (!missing) continue
          restored.push(missing)
          typed = draftWithPulledBack(typed, [missing])
          attached.push(...(missing.attachments ?? []))
        }
        // These already went to the agent: shown as sent, as the flush would.
        for (const row of kept) {
          if (row.draft) onAppendMessage(conversationId, row.draft)
        }
        for (const row of back) {
          if (unsure.includes(row)) continue
          backInComposer.add(row.id)
          unsureCopies.delete(row.id)
        }
        if (back.length === 0) return
        if (restored.length > 0) {
          putBack(conversationId, restored)
          stopPutsTextBack()
          refillComposers(conversationId)
        }
        const sure = back.length - unsure.length
        if (sure > 0) {
          onAppendMessage(
            conversationId,
            makeSystemNotice(pulledBackNotice(sure)),
          )
        }
        if (unsure.length > 0) {
          onAppendMessage(
            conversationId,
            makeSystemNotice(unsureNotice(unsure.length), 'warn'),
          )
        }
      })
      .finally(async () => {
        await Promise.allSettled(removing)
        void stopServer()
      })
    // And the draft as it is then: with what was typed meanwhile, and without
    // what had gone to the agent after all.
    const saveAsItIs = async () => {
      await isOut
      if (taking.length === 0) return
      for (let i = 0; i < SAVE_TRIES; i += 1) {
        if (await conversationsCtx.saveDraftNow(conversationId)) return
        await new Promise((resolve) => setTimeout(resolve, SAVE_AGAIN_MS))
      }
    }
    holdReload(saveAsItIs())
  }, [
    backend,
    stopAndHold,
    sessionId,
    readOnly,
    conversationsCtx,
    putBack,
    conversation.id,
    onAppendMessage,
    queuedEdits.stopped,
  ])

  // Rescue a parked stream loop: the session hit a terminal error server-side
  // (status-changed arrives on the session-directory subscription) but the
  // local `for await` is still waiting on a turn-completed that may never
  // come. Abort locally — the generator returns silently on abort, and the
  // red notice renders from the transcript's durable `error` entry.
  useEffect(() => {
    if (isStreaming && conversation.status === 'error') {
      abortRef.current?.abort()
    }
  }, [isStreaming, conversation.status])

  // One derived visual state covers both the locally initiated stream and
  // durable transcript updates received in another tab. Motion may retain the
  // previous surface briefly, but protocol truth changes here immediately.
  const turnVisualState = useMemo(
    () => deriveTurnVisualState(conversation.messages, streamingIndicator),
    [conversation.messages, streamingIndicator],
  )
  const isThinking = turnVisualState.showWaiting
  // A question card is up and only the person can move the chat on: the
  // status line says so, holding still, instead of timing a model that is
  // not what the chat waits on (the sidebar row says the same).
  const waitingOnAnswer = useMemo(
    () => isWaitingOnAnswer(conversation, streamingIndicator),
    [conversation, streamingIndicator],
  )
  // Question cards still waiting on the person: the list keeps them mounted
  // and offers a jump to any that scrolled out of view.
  // Questions being dismissed from the notice: out of its count at once,
  // while the harness settles them. Keyed to the chat they belong to.
  const [dismissing, setDismissing] = useState<{
    sessionId: string
    ids: ReadonlySet<string>
  }>(() => ({ sessionId: conversation.id, ids: new Set() }))
  const dismissedQuestions =
    dismissing.sessionId === conversation.id ? dismissing.ids : undefined
  const [dismissError, setDismissError] = useState<{
    sessionId: string
    message: string
  } | null>(null)
  const { dismissAsk, settleAsk } = backend
  // Clear a stale question: the harness closes it as dismissed and tells
  // the agent nothing (no message, no turn); a card with no ask entry gets
  // a settlement only. Either way every client shows the card dismissed.
  const dismissQuestion = useCallback(
    async (question: AwaitingQuestion) => {
      if (!dismissAsk) return
      const sessionId = conversation.id
      const mark = (add: boolean) =>
        setDismissing((current) => {
          const ids = new Set(
            current.sessionId === sessionId ? current.ids : [],
          )
          if (add) ids.add(question.questionId)
          else ids.delete(question.questionId)
          return { sessionId, ids }
        })
      mark(true)
      setDismissError(null)
      try {
        if ((await dismissAsk(sessionId, question.questionId)) === 'no-entry') {
          if (!settleAsk) throw new Error('no settlement store')
          await settleAsk(
            sessionId,
            question.questionId,
            'dismissed',
            question.turnId,
          )
        }
      } catch {
        mark(false)
        setDismissError({
          sessionId,
          message: 'Could not dismiss the question. Try again from its card.',
        })
      }
    },
    [dismissAsk, settleAsk, conversation.id],
  )
  const awaitingQuestions = useAwaitingQuestions({
    backend,
    sessionId: conversation.id,
    messages: shownMessages,
    waitingOnAnswer,
    dismissed: dismissedQuestions,
  })
  // Once every question is answered or dismissed there is nothing to wait
  // on, whatever a status not yet re-projected says.
  const showWaitingOnAnswer = waitingOnAnswer && awaitingQuestions.length > 0
  const awaitingQuestionIds = useMemo(
    () => awaitingQuestions.map((question) => question.messageId),
    [awaitingQuestions],
  )
  // Which of them the list has scrolled out of view, and its jumps: the
  // notice in the composer's tray shows while any is hidden.
  const [offscreenQuestions, setOffscreenQuestions] = useState<{
    offscreen: OffscreenQuestions
    jumps: QuestionJumps
  } | null>(null)
  const handleQuestionsOffscreen = useCallback(
    (offscreen: OffscreenQuestions, jumps: QuestionJumps) =>
      setOffscreenQuestions(offscreen.count > 0 ? { offscreen, jumps } : null),
    [],
  )

  // Pre-content phase text for the waiting indicator. Only trusted while the transcript
  // still ends at the user's message — on the real backend content arrives via
  // session events (not stream events), so once anything streamed the phase is
  // stale and mid-turn gaps fall back to the model line instead.
  const phaseDetail = (() => {
    if (!turnPhase) return null
    const last = conversation.messages[conversation.messages.length - 1] ?? null
    if (last && last.role !== 'user') return null
    switch (turnPhase) {
      case 'sending':
        return 'sending'
      case 'accepted':
        return 'queued, waiting to start'
      case 'merged':
        return 'added to the running turn'
      case 'started':
        return null
    }
  })()
  const waitingModelLabel = (() => {
    if (!effectiveModel) return 'model'
    const catalogLabel = modelOptions.find(
      (option) => option.id === effectiveModel,
    )?.label
    return formatModelLabel(
      catalogLabel ?? effectiveModel.split('::').at(-1) ?? effectiveModel,
    )
  })()
  const waitingFallback = turnVisualState.betweenSteps
    ? `continuing with ${waitingModelLabel}`
    : `waiting for ${waitingModelLabel}`

  /* Trace → message landing: a pending turn-focus for THIS session resolves
 to the transcript row to center (see lib/turn-anchor), recomputed as the
 transcript hydrates. Consumed when MessageList lands on it. A missing
 anchor drops the request only when nothing can still produce it — the
 transcript is hydrated AND no turn is running (a live turn writes its
 durable rows as it goes, so the click means "land there once it
 exists") — and only after a grace, because completion flips the status
 idle before the turn's last rows reach the transcript. So a stale
 request still can't fire on a later visit. */
  const chatFocusEvent = useChatMessageFocus()
  const chatFocus =
    chatFocusEvent && chatFocusEvent.sessionId === conversation.id
      ? chatFocusEvent
      : undefined
  const focusMessageId = useMemo(
    () =>
      !chatFocus
        ? null
        : chatFocus.entryId
          ? entryAnchorMessageId(conversation.messages, chatFocus.entryId)
          : turnAnchorMessageId(conversation.messages, chatFocus.turnId),
    [chatFocus, conversation.messages],
  )
  /* The transcript is paged: the turn may be above the loaded window. When
 no loaded row belongs to it and older history exists, ask for the pages
 back to the turn's first entry (the server widens the page to that
 block; no client cap), then let the landing below run on the result.
 One attempt per request — a turn that never wrote that entry is a miss,
 not a reason to keep paging — and the drop grace is held meanwhile. */
  const loadingOlderHistory = conversation.history?.loadingOlder === true
  const historyFetchedForFocusRef = useRef<number | null>(null)
  useEffect(() => {
    if (!chatFocus || focusMessageId !== null || !conversationsCtx) return
    if (conversation.hydrated === false || loadingOlderHistory) return
    if (conversation.history?.hasMore !== true) return
    if (historyFetchedForFocusRef.current === chatFocus.id) return
    historyFetchedForFocusRef.current = chatFocus.id
    void conversationsCtx.loadOlderMessages(conversation.id, {
      untilEntryId: chatFocus.entryId ?? turnFirstEntryId(chatFocus.turnId),
    })
  }, [
    chatFocus,
    focusMessageId,
    conversationsCtx,
    conversation.id,
    conversation.hydrated,
    conversation.history?.hasMore,
    loadingOlderHistory,
  ])
  useEffect(() => {
    if (!chatFocus) return
    if (
      !shouldDropChatFocus({
        hydrated: conversation.hydrated,
        working: conversation.status === 'working',
        anchored: focusMessageId !== null,
        loadingHistory: loadingOlderHistory,
      })
    ) {
      return
    }
    // Any dep change — anchor resolved, a turn (re)started, a new request —
    // cancels the pending drop; the id guard in clearChatMessageFocus keeps
    // a stale timer from ever dropping a newer request.
    const timer = window.setTimeout(
      () => clearChatMessageFocus(chatFocus.id),
      CHAT_FOCUS_DROP_GRACE_MS,
    )
    return () => window.clearTimeout(timer)
  }, [
    chatFocus,
    conversation.hydrated,
    conversation.status,
    focusMessageId,
    loadingOlderHistory,
  ])
  const chatFocusIdRef = useRef<number | null>(null)
  chatFocusIdRef.current = chatFocus?.id ?? null

  /* "Show in transcript" from a background item's view (acp-agents §3.3):
     its call, on a loaded page or one above, or a sub-agent's transcript. */
  const loadOlderForBackground = useMemo(() => {
    const load = conversationsCtx?.loadOlderMessages
    return load ? () => load(conversation.id) : undefined
  }, [conversationsCtx?.loadOlderMessages, conversation.id])
  const showBackgroundCall = useShowBackgroundCall({
    sessionId: conversation.id,
    messages: conversation.messages,
    hasMore: conversation.history?.hasMore === true,
    loadingOlder: loadingOlderHistory,
    historyError: conversation.history?.error,
    loadOlder: loadOlderForBackground,
    openConversation: conversationsCtx?.openConversationInPanel,
    focus: setQuoteFocusId,
  })

  /* "Show in conversation" from the context pane (chat-projects §1.3.6): a
     loaded row is landed on at once; an entry above the loaded window asks
     for the pages back to it (the older-pages read), once, then lands. */
  const [entryFocus, setEntryFocus] = useState<{
    entryId: string
    requested: boolean
  } | null>(null)
  const showInConversation = useCallback(
    (target: { entryId?: string; messageId?: string }) => {
      if (target.messageId) {
        setQuoteFocusId(target.messageId)
        return
      }
      if (target.entryId)
        setEntryFocus({ entryId: target.entryId, requested: false })
    },
    [],
  )
  useEffect(() => {
    if (!entryFocus) return
    const found = entryAnchorMessageId(
      conversation.messages,
      entryFocus.entryId,
    )
    if (found) {
      setQuoteFocusId(found)
      setEntryFocus(null)
      return
    }
    if (loadingOlderHistory) return
    if (
      entryFocus.requested ||
      !conversationsCtx ||
      conversation.history?.hasMore !== true
    ) {
      setEntryFocus(null)
      return
    }
    setEntryFocus({ ...entryFocus, requested: true })
    void conversationsCtx.loadOlderMessages(conversation.id, {
      untilEntryId: entryFocus.entryId,
    })
  }, [
    entryFocus,
    conversation.messages,
    conversation.id,
    conversation.history?.hasMore,
    loadingOlderHistory,
    conversationsCtx,
  ])

  /* Paged history: the list asks for the page above when the reader nears
 the top, and for placeholder calls when a group expands. Both are
 store actions; the view only forwards them with its conversation id. */
  const loadOlderMessages = conversationsCtx?.loadOlderMessages
  const loadActivityEntries = conversationsCtx?.loadActivityEntries
  const handleLoadOlder = useMemo(
    () =>
      loadOlderMessages
        ? () => {
            void loadOlderMessages(conversation.id)
          }
        : undefined,
    [loadOlderMessages, conversation.id],
  )
  const handleLoadActivityEntries = useMemo(
    () =>
      loadActivityEntries
        ? (entryIds: string[]) => loadActivityEntries(conversation.id, entryIds)
        : undefined,
    [loadActivityEntries, conversation.id],
  )
  const handleFocusMessageHandled = useCallback(() => {
    if (chatFocusIdRef.current !== null) {
      clearChatMessageFocus(chatFocusIdRef.current)
    }
  }, [])

  const isDock = density === 'dock'
  const compact = isDock || onBack !== undefined
  const headerPad = compact ? 'px-3 @2xl:px-4' : 'px-3 @2xl:px-6 @5xl:px-9'
  const footerPad = compact
    ? 'chat-footer-safe px-3 pb-3 pt-2 @2xl:px-4 @2xl:pb-4'
    : 'chat-footer-safe px-3 pb-3 pt-2 @2xl:px-6 @2xl:pb-5 @5xl:px-9 @5xl:pb-6'

  // Model-switch progress belongs to the composer column, like every other
  // footer notice; outside it, the panel spanned the whole pane.
  const modelSwitchPanel =
    modelSwitch.error || modelSwitch.notice ? (
      <StatusPanel
        role={modelSwitch.error ? 'alert' : 'status'}
        variant={modelSwitch.error ? 'alert' : 'info'}
        className="mb-2"
        headline={
          modelSwitch.error ? 'Model switch not completed' : 'Switching models'
        }
        detail={modelSwitch.error ?? modelSwitch.notice}
      />
    ) : null

  // Resolve the working directory to its managed worktree so landed /
  // land-blocked events can be scoped to this conversation.
  const [worktreeRefresh, setWorktreeRefresh] = useState(0)
  const worktreeInfo = useWorktreeBinding(
    conversation.workingDir ?? null,
    worktreeEnabled && workingDirEnabled,
    worktreeRefresh,
  )
  const worktreeInfoRef = useRef<WorktreeInfo | null>(worktreeInfo)
  worktreeInfoRef.current = worktreeInfo

  // Only surface events for the worktree this conversation points at or
  // claimed through this console flow — never every land on the bus.
  const eventConcernsConversation = useCallback(
    (worktreeId: string) =>
      worktreeInfoRef.current?.worktree_id === worktreeId ||
      consoleClaimFor(conversation.id)?.worktreeId === worktreeId,
    [conversation.id],
  )

  const handleLanded = useCallback(
    (evt: WorktreeLandedEvent) => {
      if (!eventConcernsConversation(evt.worktree_id)) return
      const content = formatLandedNotice(evt)
      onAppendMessage(conversation.id, makeSystemNotice(content))
      announcer.announce(content)
      setWorktreeRefresh((t) => t + 1)
    },
    [conversation.id, eventConcernsConversation, onAppendMessage, announcer],
  )

  const handleLandBlocked = useCallback(
    (evt: WorktreeLandBlockedEvent) => {
      if (!eventConcernsConversation(evt.worktree_id)) return
      const content = formatLandBlockedNotice(evt)
      onAppendMessage(conversation.id, makeSystemNotice(content, 'warn'))
      announcer.announceAssertive(content)
      setWorktreeRefresh((t) => t + 1)
    },
    [conversation.id, eventConcernsConversation, onAppendMessage, announcer],
  )

  useWorktreeEvents({
    enabled: worktreeEnabled,
    onLanded: handleLanded,
    onLandBlocked: handleLandBlocked,
  })

  // Re-scope the working directory. Allowed mid-conversation (no irreversible
  // lock); a change after the chat has started drops a visible marker so the
  // directory the agent operates in is never silently swapped.
  const handleWorkingDirChange = useCallback(
    (next: string) => {
      if (readOnly) return
      const id = conversation.id
      const prev = conversation.workingDir ?? null
      // A folder picked for a new chat is the default for the next one.
      if (conversation.draft) saveNewChatNoProject(false)
      workingDirRef.current = next
      onUpdateWorkingDir(id, next)
      // The editor follows the chat: picking a folder here repoints the
      // shared editor workspace so the editor page shows this project.
      void syncEditorWorkspace(next)
      if (!conversation.draft && next !== prev) {
        onAppendMessage(
          id,
          makeWorkingDirNotice({
            path: next,
            previousPath: prev,
            cause: 'selected',
          }),
        )
      }
    },
    [
      readOnly,
      conversation.id,
      conversation.workingDir,
      conversation.draft,
      onUpdateWorkingDir,
      onAppendMessage,
    ],
  )

  // "No project" in a new chat's folder picker: the chat starts unscoped,
  // and so does the next new chat until a folder is picked again. A chat
  // that has started keeps its folder controls as they are.
  const chooseNoProject = conversationsCtx?.chooseNoProject
  const workingDirNoProject = useMemo(
    () =>
      conversation.draft && !readOnly && chooseNoProject
        ? {
            selected: conversation.noProject === true,
            onSelect: () => {
              saveNewChatNoProject(true)
              chooseNoProject(conversation.id)
            },
          }
        : undefined,
    [
      conversation.draft,
      conversation.noProject,
      conversation.id,
      readOnly,
      chooseNoProject,
    ],
  )

  useEffect(
    () =>
      onWorkingDirectoryChangeRequest(({ sessionId, path }) => {
        if (!workingDirEnabled || sessionId !== conversation.id) return false
        handleWorkingDirChange(path)
        return true
      }),
    [conversation.id, handleWorkingDirChange, workingDirEnabled],
  )

  /* Same shape as the working-directory request above: the page asks, the
 view that owns the session decides. `handleThinkingLevelChange` is the
 one the picker calls, so a page and the picker leave the conversation in
 the same state. */
  useEffect(
    () =>
      onThinkingLevelChangeRequest(({ sessionId, level }) => {
        // An agent profile that pins the model disables the whole
        // model-and-reasoning panel, effort included, so a page must not
        // reach past a control the operator cannot use.
        if (sessionId !== conversation.id || modelLocked) return false
        handleThinkingLevelChange(level)
        return true
      }),
    [conversation.id, handleThinkingLevelChange, modelLocked],
  )

  // Picking a worktree claims it for this session; the working dir itself
  // arrives through the picker's shell-validated selection flow
  // (onWorkingDirChange with the worker-echoed canonical path), like every
  // other selection. Release any previous console claim first — the
  // registry holds one claim per session, so it must be released before it
  // is overwritten. The claim RPC is best-effort: a takeover failure (W210)
  // surfaces as a notice while the dir change still applies.
  const handlePickWorktree = useCallback(
    (wt: WorktreeInfo) => {
      const id = conversation.id
      void (async () => {
        // Strict release -> record -> claim: overwriting the local record
        // before the release settles would make the release read the NEW
        // claim (keepPath matches) and leak the previous one server-side.
        await releaseConsoleClaimIfAny(id, { keepPath: wt.path })
        recordConsoleClaim(id, { worktreeId: wt.worktree_id, path: wt.path })
        try {
          await claimWorktree(wt.worktree_id, id)
        } catch (err) {
          onAppendMessage(
            id,
            makeSystemNotice(
              `could not claim worktree ${wt.branch} — ${err instanceof Error ? err.message : String(err)}`,
              'warn',
            ),
          )
        }
        setWorktreeRefresh((t) => t + 1)
      })()
    },
    [conversation.id, onAppendMessage],
  )

  // Chat's keyboard, through the same contract a worker page uses, so the
  // palette lists these rows under "Chat" with their keys.
  useQuoteHighlights(viewRef, heldQuotes, conversation.messages)
  const agentProfileName = conversation.agentProfile?.name
  const readSelection = useCallback(() => {
    const picked = selectionQuote(
      viewRef.current,
      messagesRef.current,
      agentProfileName,
    )
    const list = viewRef.current?.querySelector('[data-message-list]')
    return picked && list
      ? { ...picked, bounds: list.getBoundingClientRect() }
      : null
  }, [agentProfileName])
  const working = conversation.status === 'working'
  // The row last clicked or focused, waiting or not: the only one the approve,
  // deny and always commands answer, wherever the focus went since. The click
  // counts by itself, since Safari does not focus a button on one.
  const usedRowRef = useRef<string | null | undefined>(undefined)
  const rememberUsedRow = (event: { target: EventTarget }) => {
    const row = (event.target as Element).closest<HTMLElement>(
      '[data-message-row]',
    )
    if (!row) return
    // A group has the key of its first row, and is itself no call: null.
    const group = row.querySelector(':scope > [data-function-call-group]')
    usedRowRef.current = group ? null : row.dataset.messageRow
  }
  useEffect(() => {
    if (!commands) return
    const messageNodes = () =>
      Array.from(
        viewRef.current?.querySelectorAll<HTMLElement>('[data-message-row]') ??
          [],
      )
    // The innermost: a group's row holds the rows of its calls.
    const focusedRow = () =>
      messageNodes()
        .filter((node) => node.contains(document.activeElement))
        .at(-1)
    const actOnFocused = (action: string) => {
      const row = focusedRow()
      const button = row?.querySelector<HTMLButtonElement>(
        `[data-message-action="${action}"]`,
      )
      if (button && !button.disabled) button.click()
    }
    // The row last used, and none while it does not wait; with no row used,
    // the only waiting call. Two are a choice the keyboard must not make.
    const approvalButton = (action: 'approve' | 'deny' | 'always-allow') => {
      const used = usedRowRef.current
      const waiting = Array.from(
        viewRef.current?.querySelectorAll('[data-approval-actions]') ?? [],
      ).filter(
        (actions) =>
          used === undefined ||
          actions.closest<HTMLElement>('[data-message-row]')?.dataset
            .messageRow === used,
      )
      return waiting.length === 1
        ? waiting[0].querySelector<HTMLButtonElement>(
            `[data-message-action="${action}"]`,
          )
        : null
    }
    const focusMessage = (delta: 1 | -1) => {
      const nodes = messageNodes()
      if (nodes.length === 0) return
      const row = focusedRow()
      const current = row ? nodes.indexOf(row) : -1
      const start = delta === 1 ? 0 : nodes.length - 1
      const index =
        current === -1
          ? start
          : Math.min(nodes.length - 1, Math.max(0, current + delta))
      const node = nodes[index]
      node.tabIndex = -1
      node.focus({ preventScroll: true })
      node.scrollIntoView({ block: 'nearest' })
    }
    return commands.register([
      {
        id: 'focus-composer',
        title: 'Focus message box',
        enabled: () => !readOnly,
        detail: 'Start typing a message',
        keywords: ['type', 'write', 'input', 'message', 'composer'],
        run: () => requestComposerFocus(composerId),
      },
      {
        id: 'next-message',
        title: 'Next message',
        detail: 'Move focus to the next message',
        keywords: ['down', 'read', 'inspect'],
        run: () => focusMessage(1),
      },
      {
        id: 'previous-message',
        title: 'Previous message',
        detail: 'Move focus to the previous message',
        keywords: ['up', 'read', 'inspect'],
        run: () => focusMessage(-1),
      },
      {
        id: 'latest',
        title: 'Scroll to latest message',
        detail: 'Jump to the end of the conversation',
        keywords: ['bottom', 'end', 'scroll', 'tail'],
        shortcut: 'End',
        run: () => {
          const list = viewRef.current?.querySelector<HTMLElement>(
            '[data-message-list]',
          )
          list?.scrollTo({ top: list.scrollHeight })
        },
      },
      {
        id: 'approve',
        title: 'Approve function call',
        detail: 'Let the waiting function call run',
        keywords: ['allow', 'yes', 'permission'],
        enabled: () => approvalButton('approve') !== null,
        run: () => approvalButton('approve')?.click(),
      },
      {
        id: 'deny',
        title: 'Deny function call',
        detail: 'Stop the waiting function call from running',
        keywords: ['reject', 'no', 'permission'],
        enabled: () => approvalButton('deny') !== null,
        run: () => approvalButton('deny')?.click(),
      },
      {
        id: 'always-allow',
        title: 'Always allow this function',
        detail: 'Approve it now and stop asking',
        keywords: ['allow', 'permission', 'session', 'trust'],
        enabled: () => approvalButton('always-allow') !== null,
        run: () => approvalButton('always-allow')?.click(),
      },
      {
        id: 'expand',
        title: 'Expand or collapse message',
        detail: 'Open or fold the focused function call',
        keywords: ['open', 'fold', 'details'],
        run: () => actOnFocused('toggle'),
      },
      {
        id: 'copy',
        title: 'Copy message',
        detail: 'Copy the focused message to the clipboard',
        keywords: ['clipboard'],
        run: () => actOnFocused('copy'),
      },
      {
        id: 'model',
        title: 'Change model',
        enabled: () => !readOnly,
        detail: 'Pick the model for this chat',
        keywords: ['provider', 'picker', 'llm', 'switch'],
        run: handleOpenModelPicker,
      },
      {
        id: 'stop',
        title: 'Stop generating',
        detail: 'Interrupt the running response',
        keywords: ['cancel', 'interrupt', 'abort'],
        shortcut: 'Escape',
        firesWhileTyping: true,
        // While a Stop goes out, too: it takes back an Enter that waits for it.
        enabled: () => working || streamingIndicator || stopGoingOut,
        run: handleStop,
      },
      ...(asideEnabled
        ? [
            {
              id: 'show-context',
              title: 'Show context pane',
              detail: 'Agents, pull requests, links, files and images',
              keywords: [
                'side panel',
                'branch',
                'changes',
                'agents',
                'subagents',
              ],
              // ⌘⌥0 on a Mac, Ctrl+Alt+0 elsewhere (§1.3.6).
              shortcut: CONTEXT_PANE_SHORTCUT,
              firesWhileTyping: true,
              enabled: () => !asideVisible,
              run: () => showAside('context'),
            },
            {
              id: 'hide-context',
              title: 'Hide context pane',
              detail: 'Close the context pane',
              keywords: ['side panel', 'close'],
              shortcut: CONTEXT_PANE_SHORTCUT,
              firesWhileTyping: true,
              enabled: () => asideVisible,
              run: hideAside,
            },
            {
              id: 'ask-in-side-chat',
              title: 'Ask in side chat',
              detail: 'Ask a quick question without leaving this chat',
              keywords: ['side panel', 'question', 'quote', 'btw'],
              run: () => {
                const picked = selectionQuote(
                  viewRef.current,
                  messagesRef.current,
                  conversation.agentProfile?.name,
                )
                if (picked) askInSideChat(picked.quote)
                else showAside('side-chat')
              },
            },
          ]
        : []),
    ])
  }, [
    commands,
    composerId,
    handleOpenModelPicker,
    handleStop,
    working,
    streamingIndicator,
    stopGoingOut,
    readOnly,
    asideEnabled,
    asideVisible,
    hideAside,
    showAside,
    askInSideChat,
    conversation.agentProfile?.name,
  ])

  const conversationBodyRef = useRef<HTMLDivElement>(null)
  // The welcome is for a chat that has nothing in it yet: a draft, or a
  // session the person opened that never started. A sub-agent's session
  // is never that, and neither is one whose transcript failed to load
  // (a read that times out leaves it "hydrated" and empty): both would
  // otherwise read as a blank new chat, inviting a message into a session
  // that is someone else's work.
  const transcriptLoadFailed = Boolean(
    conversationsCtx?.conversationLoadErrors?.[conversation.id],
  )
  const freshChat =
    conversation.draft === true ||
    (conversation.started !== true &&
      !conversation.parentId &&
      !conversation.spawnedBy)
  // A chat bound to a session from its agent's own list (`ade::conversations::attach`): the agent holds the earlier messages.
  const continuedEmpty =
    !side &&
    imported &&
    conversation.sessionMetadata?.external_source === conversation.harness &&
    shownMessages.length === 0 &&
    conversation.hydrated !== false &&
    !transcriptLoadFailed &&
    !isThinking &&
    // The line stands in for the welcome only: a missing, stopped or failing harness keeps its recovery screen.
    resolveEmptyState(
      conversationsCtx,
      density,
      undefined,
      undefined,
      ownModelList,
    ).variant === 'ready'
  const continuedName = harnessEntry(
    harnessCatalog,
    conversation.harness ?? '',
  ).name
  const continuedLine = (
    <p
      data-continued-session
      className="flex items-start gap-2 font-inter text-body leading-5 text-ink-faint"
    >
      <Info className="mt-0.5 size-4 shrink-0" aria-hidden />
      {`This chat continues “${conversation.title}” in ${continuedName}. ${continuedName} remembers the earlier messages; they are not shown here.`}
    </p>
  )
  const welcome =
    !side &&
    !continuedEmpty &&
    !readOnly &&
    freshChat &&
    !transcriptLoadFailed &&
    shownMessages.length === 0 &&
    !isThinking &&
    !streamingIndicator &&
    conversation.hydrated !== false &&
    !harnessBlocked &&
    // While the harness probe or the first catalog read is in flight the
    // welcome holds, as the empty state's "ready" hero does: deciding only
    // once the models arrive docked the composer at the foot first, then
    // threw it 370px up to the centre under the pointer.
    (!conversationsCtx ||
      modelOptions.length > 0 ||
      catalogLoading ||
      !harnessControls.model)
  // The profile, and a draft's harness, are fixed once the conversation has a
  // message (D5), which a notice is not; a started chat's harness moves only through harness::switch.
  const selectionLocked =
    streamingIndicator ||
    harnessBlocked ||
    (!importedAwaitingSetup &&
      (sessionHydrating ||
        conversation.started === true ||
        !hasOnlyNotices(conversation)))
  const draftHarness = conversation.draft === true
  const harnessPicker =
    harnessUi && conversationsCtx ? (
      <HarnessPicker
        catalog={harnessCatalog}
        value={harnessId}
        locked={draftHarness && selectionLocked}
        disabled={readOnly || harnessSwitch.pending}
        // Idle reads isStreaming and serverWorking, not streamingIndicator,
        // which turns false at Stop while the harness still runs the turn.
        switchBlock={
          draftHarness
            ? undefined
            : (entry) =>
                harnessSwitchBlock(
                  harnessCatalog,
                  {
                    harness: conversation.harness,
                    legacyHarness: conversation.legacyHarness,
                    parentId: conversation.parentId,
                    idle: !isStreaming && !serverWorking,
                  },
                  entry,
                )
        }
        onOpen={() => void refreshHarnessCatalog()}
        onChange={(next) => {
          if (draftHarness)
            conversationsCtx.setHarness(
              conversation.id,
              next,
              // iii starts where a new chat does; another harness's list is
              // read once it is picked, and the person chooses from it.
              next === DEFAULT_HARNESS_ID
                ? conversationsCtx.newChatModel()
                : null,
            )
          else void harnessSwitch.request(harnessEntry(harnessCatalog, next))
        }}
      />
    ) : undefined
  // A started chat keeps its profile (its instructions are already in the
  // session's context, and swapping in place would not take them out).
  // Picking another one offers a new chat with it instead, which is sent a
  // summary of this one as its first message (lib/chat-handoff).
  const canHandoff =
    !!onStartNewChat &&
    !readOnly &&
    !streamingIndicator &&
    !harnessBlocked &&
    !sessionHydrating &&
    (conversation.started === true || conversation.messages.length > 0)
  // Right after `/clear` there is nothing to hand over: the new chat is empty.
  const startsEmpty =
    conversation.messages.some((m) => m.role === 'system' && m.cleared) &&
    !saidSinceFresh(conversation.messages)
  const startHandoff = async () => {
    const profile = handoffProfile
    if (!profile || !onStartNewChat) return
    const summary = startsEmpty
      ? null
      : await summarizeForHandoff(await getIiiClient(), {
          sessionId: conversation.id,
          model: conversation.model ?? null,
          messages: conversation.messages,
        })
    onStartNewChat({
      // Sent as the new chat's first message once it can send; it names
      // this chat so the new agent can read it when the summary falls short.
      text:
        summary === null
          ? ''
          : handoffMessage(summary, {
              title: conversation.title,
              sessionId: conversation.id,
            }),
      // It carries on this chat's work, under this chat's name.
      ...(summary === null ? {} : { title: conversation.title }),
      // The profile brings its own model and effort; without them the new
      // chat keeps this one's.
      model: profile.model ?? conversation.model ?? null,
      thinkingLevel: profile.reasoningEffort ?? thinkingLevel,
      workingDir: conversation.workingDir ?? null,
      ...(conversation.workingDir ? {} : { noProject: true }),
      agentProfile: profile,
      systemPrompt: DEFAULT_SYSTEM_PROMPT_STATE,
      attachments: [],
    })
  }
  const handoffDialog = (
    <ConfirmDialog
      open={handoffProfile !== null}
      onOpenChange={(open) => {
        if (!open) setHandoffProfile(null)
      }}
      title="Start a new chat?"
      description={
        startsEmpty
          ? "An agent can't change mid-chat. The new chat starts with the agent you picked."
          : "An agent can't change mid-chat. The new chat starts with the agent you picked and sends it a summary of this one right away."
      }
      confirmLabel="Start new chat"
      busyLabel="Writing summary"
      cancelLabel="Keep this chat"
      onConfirm={startHandoff}
    />
  )
  // Profiles and kits hold only on iii (D2): a harness without them has no
  // profile picker.
  const agentPicker =
    conversationsCtx && !side && harnessControls.profiles ? (
      <>
        <AgentProfilePicker
          key={conversation.id}
          systemPrompt={effectiveSystemPrompt}
          onSystemPromptChange={(next) =>
            conversationsCtx.setSystemPrompt(conversation.id, next)
          }
          agentProfile={conversation.agentProfile}
          onAgentProfileChange={(next, options) =>
            conversationsCtx.setAgentProfile(conversation.id, next, options)
          }
          preselectDefaultAgent={conversation.draft === true && !harnessBlocked}
          selectionLocked={selectionLocked}
          onPickInNewChat={canHandoff ? setHandoffProfile : undefined}
        />
        {handoffDialog}
        {composerControls?.agent}
      </>
    ) : undefined

  const canEditQueued = (id: string) =>
    !!backend.removeQueued && queuedForEdit.some((m) => m.id === id)
  const editQueued = (id: string) =>
    setEditQueuedRequest((prev) => ({ id, nonce: (prev?.nonce ?? 0) + 1 }))
  const canSendQueuedNow = (id: string) =>
    chatCaps.sendQueued &&
    !!backend.sendQueued &&
    !pendingQueueIds.has(id) &&
    !sendingNow.has(id) &&
    canGoNow(
      serverQueued.find((row) => row.id === id),
      isStreaming || serverWorking,
      harnessId === DEFAULT_HARNESS_ID
        ? 'iii'
        : harnessControls.steer
          ? 'steers'
          : 'waits',
    )
  // Another harness's agent has what joined its turn already: what still waits there does not.
  const joinsTurn = (id: string) =>
    harnessId === DEFAULT_HARNESS_ID &&
    serverQueued.some((row) => row.id === id && row.joins)
  const modelOf = (id: string) => {
    const row = serverQueued.find((each) => each.id === id)
    return runsOn(
      row && pickOnItsWay ? rowOn(row, pickOnItsWay, harnessId) : row,
      modelOptions,
    )
  }
  const queue =
    !readOnly && visibleQueued.length > 0 ? (
      <QueuedStrip
        rows={visibleQueued.map((row) => ({
          ...row,
          attachments: queuedDrafts.find((draft) => draft.id === row.id)
            ?.attachments,
          editing: row.id === browsedQueuedId,
          joins: joinsTurn(row.id),
          model: modelOf(row.id),
        }))}
        onCancelEdit={() => setCancelEditRequest((count) => count + 1)}
        // No edits while they are being delivered: the person would lose.
        draining={drainingQueue}
        // As in T3 there is one Resume, the message box's: it goes on and then
        // sends these. That one is Stop while a turn runs. While it can't go on
        // (a card, a harness that is away), this one still sends them.
        onResume={
          resume.resume || resume.reading ? undefined : heldQueue.resume
        }
        resuming={
          heldQueue.resuming ||
          resume.resuming ||
          !!browsedQueuedId ||
          stopGoingOut
        }
        canEdit={canEditQueued}
        canRemove={(id) => !!backend.removeQueued && !pendingQueueIds.has(id)}
        onEdit={editQueued}
        onRemove={(id) => void removeQueuedRow(id)}
        canMove={(id) => !!backend.moveQueued && !pendingQueueIds.has(id)}
        canSendNow={canSendQueuedNow}
        onSendNow={(id) => void sendQueuedNow(id)}
        onMove={(id, beforeId) => void moveQueuedRow(id, beforeId)}
      />
    ) : undefined
  // The queue's two keys, for the chat that has the focus and before its message
  // box hears them.
  const onQueueKey = (event: React.KeyboardEvent) => {
    const target = event.target as HTMLElement
    const inBox = target.closest('.composer-shell') !== null
    if (
      !queue ||
      event.nativeEvent.isComposing ||
      // A dialog's keys come through here too, though it stands elsewhere.
      !event.currentTarget.contains(target) ||
      // Another field's, a terminal's among them.
      (!inBox && target.closest('input, textarea, [contenteditable="true"]'))
    ) {
      return
    }
    if (matchesKeybinding('queue.sendFirst', event.nativeEvent)) {
      // Both chords can be about what is written: one of them sends it, or does the opposite
      // of the follow-up setting while a turn runs that a message could join.
      const isAboutDraft = event.shiftKey
        ? sendKey === 'mod-enter' && canJoin && (isStreaming || serverWorking)
        : bindingMatchesEvent('Mod+Enter', event.nativeEvent)
      const draft = isAboutDraft ? storedDraft?.() : undefined
      if (
        inBox &&
        (draft?.text.trim() ||
          draft?.attachments.length ||
          (isAboutDraft && browsedQueuedId))
      ) {
        return
      }
      event.preventDefault()
      event.stopPropagation()
      const { id, held, unconfirmed } = visibleQueued[0]
      const delivering = drainingQueue && !held
      if (
        !event.repeat &&
        !delivering &&
        // The agent may have it: sent twice only by its own button.
        !unconfirmed &&
        id !== browsedQueuedId &&
        canSendQueuedNow(id)
      ) {
        void sendQueuedNow(id)
      }
      return
    }
    if (
      matchesKeybinding('queue.editLatest', event.nativeEvent) &&
      inBox &&
      // Elsewhere the key moves the caret.
      isCaretAtStart(target) &&
      browsedQueuedId === null
    ) {
      const { id } = visibleQueued[visibleQueued.length - 1]
      if (drainingQueue || !canEditQueued(id)) return
      event.preventDefault()
      event.stopPropagation()
      if (!event.repeat) editQueued(id)
    }
  }

  const view = (
    <section
      ref={viewRef}
      onKeyDownCapture={onQueueKey}
      onFocusCapture={rememberUsedRow}
      onPointerDownCapture={rememberUsedRow}
      data-chat-session-id={conversation.id}
      data-chat-session-hydrated={conversation.hydrated}
      data-phone-chrome={phoneViewport ? '' : undefined}
      className="conversation-surface @container flex-1 flex flex-col min-w-0 min-h-0"
    >
      {side ? null : (
        <PageHeader
          /* Dark: the header sits on the chat's black canvas, framed by a
 neutral-900 edge on its bottom and sides. */
          className={cn(headerPad, 'dark:bg-panel dark:border-x dark:border-b')}
          onClose={onRequestClose}
          actions={
            readOnly ? undefined : (
              <div className="flex items-center gap-1.5 font-sans text-sm">
                {/* Header read-outs share ONE surface. This system draws no
 lines (index.css:44-52 — rule/rule-2 are transparent in both
 themes), so a group is a fill, not a run of dividers. It also
 keeps the related session metadata visually together.
 The group stays at every pane width; each read-out owns its
 narrow form under a 30rem pane (`@container`, the design
 system's narrow-container threshold): the context meter —
 built-in or the harness chip — drops to its `used/usable`
 counts, the sandbox chip is already `⬚ N`. Under 24rem the
 back arrow and the title come first: the meter keeps its ring
 alone, the group and the status dot tighten, and nothing in
 here ever slides over the title side. */}
                <div className="flex h-7 items-center gap-3 px-1 @max-[24rem]:gap-2 @max-[24rem]:px-0.5">
                  {sessionChips}
                  {hasInjectedContextChip ? null : (
                    <ContextUsage
                      messages={conversation.messages}
                      contextWindow={contextWindow}
                      reported={reportedContext}
                      autocompact={autocompact ?? undefined}
                    />
                  )}
                </div>
                {asideEnabled ? (
                  /* The pane button (§1.3.4): panel-right, panel-right-close
                     while the pane is open beside the chat; on a phone it
                     opens the drawer. No item count on it: a filled number
                     on an icon reads as something waiting to be handled,
                     and these are just what the chat has touched. The
                     count lives on the pane's Context tab. */
                  <IconButton
                    label={
                      asideVisible ? 'Hide context pane' : 'Show context pane'
                    }
                    aria-expanded={asideVisible}
                    data-context-pane-button=""
                    size={phoneViewport ? 'touch' : 'md'}
                    className="relative"
                    onClick={() =>
                      asideVisible
                        ? hideAside()
                        : phoneViewport
                          ? setAsideSheetOpen(true)
                          : showAside('context')
                    }
                  >
                    {asideVisible ? (
                      <PanelRightClose aria-hidden />
                    ) : (
                      <PanelRight aria-hidden />
                    )}
                  </IconButton>
                ) : null}
                {/* Status sits OUTSIDE the group — it is state, not a control.
 The dot alone carries it (green ready, pulsing accent
 working, red error); the word lives in the tooltip and in an
 sr-only role="status" span so transitions still announce.
                `self-stretch px-1` turns a 6px dot into a full-height hover
 target without letting an error widen the header. */}
                <Tooltip>
                  {/* viewport: phone chrome — hidden from the phone header, touch size */}
                  <TooltipTrigger
                    render={
                      <div className="flex size-12 items-center justify-center max-sm:hidden sm:size-10 @5xl:self-stretch @5xl:size-auto @5xl:px-1 @max-[24rem]:w-4">
                        <StatusDot
                          tone={
                            conversation.status === 'error'
                              ? 'alert'
                              : streamingIndicator
                                ? 'accent'
                                : 'ok'
                          }
                          pulse={streamingIndicator}
                        />
                        <span role="status" className="sr-only">
                          {streamingIndicator
                            ? 'working'
                            : conversation.status === 'error'
                              ? 'error'
                              : 'ready'}
                        </span>
                      </div>
                    }
                  />
                  <TooltipContent side="bottom">
                    {conversation.status === 'error'
                      ? `error${conversation.statusReason ? ` — ${conversation.statusReason}` : ''}`
                      : streamingIndicator
                        ? 'working'
                        : 'ready'}
                  </TooltipContent>
                </Tooltip>
              </div>
            )
          }
        >
          <div className="flex min-w-0 flex-1 items-center gap-2 font-sans text-sm text-ink-faint">
            {onBack ? (
              <IconButton
                label="Show chats"
                aria-label="show chats"
                // Phone: the app bar's 44px column, so this icon sits
                // straight under the workspace menu's.
                size={phoneViewport ? 'touch' : 'sm'}
                onClick={onBack}
                className={phoneViewport ? 'relative' : 'relative -ml-1'}
              >
                {/* Under a finger the hit area grows to 48px. */}
                <span
                  className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
                  aria-hidden="true"
                />
                <Sidebar aria-hidden className="size-5 shrink-0" />
              </IconButton>
            ) : null}
            {/* Who runs this chat (D7): the harness's mark before the title.
 A phone's app bar already carries iii's mark, so there it shows
 only for another harness. */}
            {harnessUi &&
            !(phoneViewport && harness.id === DEFAULT_HARNESS_ID) ? (
              <span
                role="img"
                aria-label={`Harness: ${harness.name}`}
                title={`${harness.name} runs this chat`}
                data-chat-harness-mark={harness.id}
                className="flex shrink-0 items-center text-ink-faint"
              >
                <HarnessMark harness={harness} />
              </span>
            ) : null}
            <h2
              className={cn(
                'min-w-0 truncate font-medium text-ink',
                // Phone: the chat's name is the screen's title.
                phoneViewport && 'text-base font-semibold',
              )}
              title={panelTitle ?? 'Chat'}
            >
              {canEditDetails ? (
                /* The name opens Conversation details (§1.3.4). */
                <Pressable
                  onClick={() => openDetails()}
                  className="max-w-full truncate rounded-sm text-left hover:text-ink"
                >
                  {panelTitle ?? 'Chat'}
                </Pressable>
              ) : (
                (panelTitle ?? 'Chat')
              )}
            </h2>
            {/* Beside the title only what sets this chat apart: read-only,
 or an agent other than the default. The model is in the composer. */}
            {headerAside ? (
              <>
                <span className="shrink-0 text-ink-ghost" aria-hidden>
                  ·
                </span>
                <span className="min-w-0 shrink-[2] truncate">
                  {headerAside}
                </span>
              </>
            ) : null}
          </div>
        </PageHeader>
      )}
      {!side && (chatProject || chipAccount || chipAutocompact !== null) ? (
        /* The chips row under the header (chat-projects §1.3.4): the
           project and folder chips. The description is not shown here; it
           lives in Conversation details. */
        <div
          data-chat-header-details=""
          className={cn(
            headerPad,
            'flex min-w-0 shrink-0 flex-col gap-1.5 pb-2 font-sans dark:border-x',
          )}
        >
          {chatProject || chipAccount || chipAutocompact !== null ? (
            /* Pulled out by the chips' own inset so the project's glyph
               lines up with the title above. */
            <div className="-ml-1.5 flex min-w-0 flex-wrap items-center gap-1">
              {chatProject ? (
                <Pressable
                  data-project-chip=""
                  onClick={() =>
                    requestProjectDialog({
                      mode: 'edit',
                      projectId: chatProject.id,
                    })
                  }
                  className="inline-flex h-6 max-w-48 items-center gap-1.5 rounded-sm px-1.5 text-xs text-ink hover:bg-surface-hover"
                >
                  <ProjectDot color={chatProject.color} />
                  <span className="truncate">{chatProject.name}</span>
                </Pressable>
              ) : null}
              {chatProject && conversation.workingDir ? (
                <span
                  data-folder-chip=""
                  data-keep-mono=""
                  title={conversation.workingDir}
                  className="inline-flex h-6 min-w-0 max-w-72 items-center gap-1.5 font-mono text-meta text-ink-faint"
                >
                  {/* A breadcrumb, not a second chip: the project names the
                      folder's colour, so the path needs no glyph of its own. */}
                  <span aria-hidden className="text-ink-ghost">
                    /
                  </span>
                  <MiddleTruncatePath
                    path={tildePath(conversation.workingDir)}
                    title={conversation.workingDir}
                  />
                </span>
              ) : null}
              {chipAccount ? (
                /* The account chip (§4.3.3, D138): Conversation details on
                   the account row. */
                <Pressable
                  data-account-chip={chipAccount.id}
                  disabled={!canEditDetails}
                  onClick={() => openDetails('account')}
                  title={ACCOUNT_ROW_LABEL}
                  className="inline-flex h-6 max-w-48 items-center gap-1.5 rounded-sm px-1.5 text-xs text-ink-faint enabled:hover:bg-surface-hover enabled:hover:text-ink disabled:opacity-100"
                >
                  <AccountDot color={chipAccount.color} />
                  <span className="truncate">{chipAccount.name}</span>
                </Pressable>
              ) : null}
              {chipAutocompact !== null ? (
                /* The auto-compact chip (§3.3.3): only when a size below
                   the model's limit applies; Conversation details on the
                   Auto-compact row. */
                <Pressable
                  data-autocompact-chip={chipAutocompact}
                  disabled={!canEditDetails}
                  onClick={() => openDetails('autocompact')}
                  title={AUTOCOMPACT_LABEL}
                  className="inline-flex h-6 max-w-48 items-center gap-1.5 rounded-sm px-1.5 text-xs text-ink-faint enabled:hover:bg-surface-hover enabled:hover:text-ink disabled:opacity-100"
                >
                  <span className="truncate">
                    {autocompactChipText(chipAutocompact)}
                  </span>
                </Pressable>
              ) : null}
            </div>
          ) : null}
        </div>
      ) : null}
      {conversationsCtx && !side ? (
        <ConversationDetailsDialog
          open={detailsOpen}
          conversation={conversation}
          onOpenChange={setDetailsOpen}
          initialSection={detailsSection}
          onSave={(draft) =>
            conversationsCtx.saveDetails(conversation.id, draft)
          }
          projects={chatProjects.available ? chatProjects.projects : undefined}
          provider={chatProvider}
          lockedResolution={lockedAccount ? accountResolution : null}
        />
      ) : null}
      <div
        ref={conversationBodyRef}
        className="chat-conversation-body flex min-h-0 flex-1 flex-col"
        data-welcome={welcome || undefined}
      >
        <WelcomeHandoff
          bodyRef={conversationBodyRef}
          welcome={welcome}
          sent={shownMessages.length > 0 || isThinking}
          conversationId={conversation.id}
        />
        <ChatFileNavigation
          messages={conversation.messages}
          historyComplete={
            conversation.hydrated !== false &&
            conversation.history?.hasMore !== true
          }
          workingDir={conversation.workingDir ?? null}
          enabled={workingDirEnabled}
        >
          <RegisteredObserverStatusProvider
            loaded={observersSnapshotSessionId === conversation.id}
            observersById={observersById}
          >
            <AskInSideChatContext.Provider value={sideChatValue}>
              <SideChatQuotesContext.Provider value={sideQuotesValue}>
                <SideChatRepliesContext.Provider value={sideRepliesValue}>
                  <LockedAccountContext.Provider value={lockedAccount}>
                    <ReplyHarnessContext.Provider value={replyHarness}>
                      <BackgroundStoreContext.Provider value={backgroundStore}>
                        <MessageList
                          messages={shownMessages}
                          header={
                            side && shownMessages.length === 0
                              ? side.empty
                              : continuedEmpty
                                ? continuedLine
                                : undefined
                          }
                          startedBy={startedByLine(
                            conversation.sessionMetadata,
                          )}
                          agentName={conversation.agentProfile?.name}
                          sessionId={conversation.id}
                          spawnContext={{
                            title: conversation.title,
                            model: effectiveModel,
                            appearance: conversation.subagentAppearance && {
                              ...conversation.subagentAppearance,
                              name:
                                subagentName(conversation) ??
                                conversation.subagentAppearance.name,
                            },
                          }}
                          transcriptHydrated={conversation.hydrated !== false}
                          isThinking={isThinking || showWaitingOnAnswer}
                          waitingOnPerson={showWaitingOnAnswer}
                          turnVisualPhase={turnVisualState.phase}
                          turnKey={turnVisualState.turnKey}
                          thinkingDetail={
                            showWaitingOnAnswer
                              ? WAITING_ON_ANSWER_LABEL
                              : conversation.status === 'working' &&
                                  conversation.statusReason
                                ? conversation.statusReason
                                : (phaseDetail ?? waitingFallback)
                          }
                          density={density}
                          onResolveApproval={resolveApproval}
                          onAlwaysAllow={handleAlwaysAllow}
                          onResolveFilesystemAccess={handleFilesystemResolve}
                          onManageFilesystemAccess={
                            handleManageFilesystemAccess
                          }
                          onConfigureProvider={handleConfigureProvider}
                          ownModelList={ownModelList}
                          workingDir={conversation.workingDir ?? null}
                          onWorkingDirChange={
                            workingDirEnabled
                              ? handleWorkingDirChange
                              : undefined
                          }
                          defaultWorkingDir={defaultWorkingDir}
                          worktreePicker={
                            worktreeEnabled
                              ? { enabled: true, onPick: handlePickWorktree }
                              : undefined
                          }
                          observersById={observersById}
                          awaitingQuestionIds={awaitingQuestionIds}
                          onQuestionsOffscreen={handleQuestionsOffscreen}
                          focusMessageId={quoteFocusId ?? focusMessageId}
                          onFocusMessageHandled={() => {
                            setQuoteFocusId(null)
                            handleFocusMessageHandled()
                          }}
                          history={side ? undefined : conversation.history}
                          onLoadOlder={side ? undefined : handleLoadOlder}
                          onLoadActivityEntries={handleLoadActivityEntries}
                          onShowObservers={
                            asideEnabled ? showObservers : undefined
                          }
                          queue={queue}
                          queuedCount={queue ? visibleQueued.length : 0}
                        />
                      </BackgroundStoreContext.Provider>
                    </ReplyHarnessContext.Provider>
                  </LockedAccountContext.Provider>
                </SideChatRepliesContext.Provider>
              </SideChatQuotesContext.Provider>
            </AskInSideChatContext.Provider>
          </RegisteredObserverStatusProvider>
        </ChatFileNavigation>
        <LiveRegion announcement={announcer.announcement} />
        {modelSwitch.dialog}
        {harnessSwitch.dialog}
        {readOnly ? (
          <footer className={footerPad}>
            <div className="mx-auto max-w-190">
              {modelSwitchPanel}
              {/* A sub-agent's transcript is read-only, and its
                  background items are its own: their tray, and the view its
                  chips and monitor cards open. */}
              <ConversationBackground
                store={backgroundStore}
                onShowInTranscript={showBackgroundCall}
              />
              <p className="text-sm text-ink-faint">
                This conversation is read-only.
              </p>
            </div>
          </footer>
        ) : (
          <footer className={footerPad}>
            {fileOpenError ? (
              <p
                role="alert"
                className="mx-auto max-w-190 break-words text-xs text-alert"
              >
                {fileOpenError}
              </p>
            ) : null}
            <div className="mx-auto max-w-190">
              {modelSwitchPanel}
              {conversationsCtx ? (
                <ActiveSubagentChips
                  className="mb-1 px-1"
                  conversations={conversationsCtx.conversations}
                  rootSessionId={conversation.id}
                  connectionState={conversationsCtx.connectionState}
                  onOpen={conversationsCtx.openConversationInPanel}
                />
              ) : null}
              <ConversationBackground
                store={backgroundStore}
                onShowInTranscript={showBackgroundCall}
              />
              <ChecklistStatus key={conversation.id} lists={checklists} />
              {checklistShown(checklists.list) ? (
                <ChecklistDock
                  list={checklists.list}
                  running={streamingIndicator}
                />
              ) : null}
              <QuestionNotice
                questions={awaitingQuestions}
                onDismiss={
                  dismissAsk && !readOnly ? dismissQuestion : undefined
                }
                error={
                  dismissError?.sessionId === conversation.id
                    ? dismissError.message
                    : null
                }
                notice={
                  offscreenQuestions
                    ? {
                        next: offscreenQuestions.offscreen.target,
                        direction: offscreenQuestions.offscreen.direction,
                        jumps: offscreenQuestions.jumps,
                      }
                    : null
                }
              />
              {sessionTurnSummaries ? (
                <div
                  className="flex flex-wrap items-center justify-end gap-1.5 px-1"
                  data-chat-turn-summary-slot
                >
                  {sessionTurnSummaries}
                </div>
              ) : null}
              {checkingImportedTurn && !importTurnError && (
                <p role="status" className="mb-2 px-1 text-sm text-ink-faint">
                  Checking chat state…
                </p>
              )}
              {importTurnError && (
                <StatusPanel
                  role="alert"
                  variant="alert"
                  className="mb-2"
                  icon={<TriangleAlert className="h-full w-full" />}
                  headline="Could not check conversation state"
                  detail={importTurnError}
                  action={
                    <Button
                      variant="pill"
                      size="sm"
                      onClick={() => {
                        setImportTurnError(null)
                        setImportedTurnEstablished(null)
                        setImportCheck((attempt) => attempt + 1)
                      }}
                    >
                      Retry
                    </Button>
                  }
                />
              )}
              {importNeedsSetup && (
                <p role="status" className="mb-2 px-1 text-sm text-ink-faint">
                  Choose an ADE model and working directory to continue this
                  conversation.
                  {!workingDirEnabled &&
                    ' The working-directory picker requires the shell worker.'}
                </p>
              )}
              {/* The harness holds the session to the functions it was opened
                  with, so nothing typed here brings back another. A fork
                  carries the id of the chat it came from: it isn't held. */}
              {conversation.sessionMetadata?.held_to_reads ===
                conversation.id && (
                <p
                  data-held-to-reads=""
                  className="mb-1 px-1 font-inter text-xs text-ink-faint"
                >
                  This chat only reads. Open a new chat to change things.
                </p>
              )}
              {side?.metaLine ? (
                <p
                  data-side-chat-meta=""
                  className="mb-1 truncate px-1 font-inter text-xs text-ink-faint"
                >
                  {side.metaLine}
                </p>
              ) : null}
              {limitCard ? (
                <LimitCard
                  model={limitCard}
                  data={claudeAccounts}
                  time={{ now: Date.now() }}
                  locked={lockedAccount}
                  followsGlobal={
                    accountResolution?.source === 'global' &&
                    limitCard.account === claudeAccounts.claude?.global
                  }
                  onPin={pinConversationAccount}
                  onSetGlobal={switchGlobalAccount}
                  onRetry={retryFailedTurn}
                  onOpenAccounts={() => requestClaudeAccountsDialog()}
                  onDismiss={() => {
                    dismissLimit(conversation.id, limitCard.key)
                    setLimitTick((tick) => tick + 1)
                  }}
                />
              ) : null}
              <Composer
                attachmentSessionId={conversation.id}
                projectColor={composerProjectColor}
                key={composerGeneration}
                model={effectiveModel ?? side?.locked?.model ?? null}
                lockedModel={
                  side?.locked
                    ? { label: side.locked.label, hint: SIDE_CHAT_LOCK_HINT }
                    : undefined
                }
                modelOptions={modelOptions}
                catalogLoading={catalogLoading}
                modelPickerOpenRequest={modelPickerOpenRequest}
                modelLocked={
                  modelSwitch.pending ||
                  harnessSwitch.pending ||
                  (!importedAwaitingSetup && (modelLocked || sessionHydrating))
                }
                picksForQueued={picksForQueued}
                functionEntries={functionEntries}
                searchFiles={searchFiles}
                mentionContext={mentionContext}
                onOpenFileMention={
                  workingDirEnabled ? handleOpenFileMention : undefined
                }
                permissionMode={approvalSettings.settings.mode}
                permissionModeLoading={!approvalSettings.loaded}
                showPermissionMode={approvalEnabled}
                thinkingLevel={thinkingLevel}
                onThinkingLevelChange={handleThinkingLevelChange}
                speed={speed}
                onSpeedChange={side ? undefined : handleSpeedChange}
                onModelChange={modelSwitch.request}
                showWorkingDir={workingDirEnabled && !side}
                workingDirPending={workingDirPending && !side}
                workingDir={conversation.workingDir ?? null}
                workingDirNoProject={workingDirNoProject}
                showMemoryBank={
                  !side &&
                  backend.id === 'real' &&
                  (conversationsCtx?.memoryAvailable ?? false)
                }
                memoryBank={conversation.memoryBank ?? null}
                onMemoryBankChange={(next) =>
                  conversationsCtx?.setMemoryBank(conversation.id, next)
                }
                agentOptions={agentOptions}
                workingDirLocked={false}
                defaultWorkingDir={defaultWorkingDir}
                onWorkingDirChange={handleWorkingDirChange}
                worktreePicker={
                  worktreeEnabled
                    ? { enabled: true, onPick: handlePickWorktree }
                    : undefined
                }
                onPermissionModeChange={(next) =>
                  void approvalSettings.setMode(next)
                }
                initialText={composerInitialText}
                onTextChange={handleComposerTextChange}
                initialAttachments={composerInitialAttachments}
                onAttachmentsChange={handleComposerAttachmentsChange}
                syncedAttachments={conversation.draftAttachments}
                composerActions={composerActions}
                agentPicker={agentPicker}
                harnessPicker={harnessPicker}
                harnessControls={harnessControls}
                harness={harnessUi ? harnessId : undefined}
                modelProviders={
                  ownModelList ? ownModels.presentProviders : undefined
                }
                showSuggestions={welcome}
                composerControls={composerControls?.footer}
                projectControls={composerControls?.project}
                onSubmit={handleSubmit}
                onStop={handleStop}
                onResume={resume.resume}
                resuming={resume.resuming}
                stopping={stopping || stopGoingOut}
                queuedForEdit={backend.removeQueued ? queuedForEdit : undefined}
                onEditQueued={
                  backend.removeQueued ? queuedEdits.edit : undefined
                }
                onReserveQueued={
                  backend.removeQueued ? queuedEdits.reserve : undefined
                }
                onReleaseQueued={
                  backend.removeQueued ? queuedEdits.release : undefined
                }
                onAbandonQueued={
                  backend.removeQueued ? queuedEdits.abandon : undefined
                }
                onQueuedEditChange={keepQueuedEdit}
                onBrowseChange={setBrowsedQueuedId}
                editQueuedRequest={editQueuedRequest}
                cancelEditRequest={cancelEditRequest}
                storedDraft={storedDraft}
                isStreaming={streamingIndicator}
                queueWhileStreaming={!!backend.queueMessage}
                followUp={
                  canJoin && (isStreaming || serverWorking)
                    ? followUp
                    : undefined
                }
                blocked={harnessBlocked}
                submitBlocked={composerBlocked}
                // Blocks that end by themselves: an Enter meanwhile waits for
                // it instead of doing nothing. The folder is checked after
                // every turn.
                holdSubmit={
                  sessionHydrating ||
                  workingDirResolving ||
                  (checkingImportedTurn && !importTurnError) ||
                  switching ||
                  startingModelComing ||
                  preparing > 0 ||
                  stopGoingOut
                }
                insertsWait={preparing > 0}
                dropHeld={failedSwitches}
                onHeldDropped={tellNotSent}
                dropHeldSubmit={heldSendDrops}
                onHeld={onUsed}
                heldSends={heldSendsRef}
                claimDraftSend={claimComposerSend}
                slashCommands={chatCommands.commands}
                autoFocus={
                  (caret === 'box' ||
                    (caret === 'free' &&
                      (side
                        ? side.autoFocus === true
                        : focusComposerOnOpen))) &&
                  !harnessBlocked
                }
                externalInput={!side}
                composerId={composerId}
                sessionId={conversation.id}
                compact={side?.compact}
                header={
                  freshSession || side?.quote ? (
                    <>
                      {freshSession ? (
                        <FreshSessionBanner
                          starting={freshSession === 'starting'}
                          onUndo={keepThisSession}
                        />
                      ) : null}
                      {side?.quote ? (
                        <QuoteChip
                          quote={side.quote}
                          onRemove={side.onRemoveQuote}
                          compact={side.compact}
                        />
                      ) : null}
                    </>
                  ) : undefined
                }
                inputLabel={side?.placeholder}
                idlePlaceholder={
                  side?.placeholder ??
                  idleComposerPlaceholder(
                    conversation.agentProfile,
                    conversation.messages.length > 0,
                  )
                }
                blockedPlaceholder={
                  conversationsCtx
                    ? harnessComposerPlaceholder(conversationsCtx.harnessStatus)
                    : undefined
                }
              />
            </div>
          </footer>
        )}
      </div>
      {workingDirEnabled ? (
        <FilesystemAccessDialog
          open={filesystemDialogOpen}
          onOpenChange={setFilesystemDialogOpen}
          workingDir={conversation.workingDir ?? null}
          grants={filesystemGrants.grants}
          grantsSupported={filesystemGrants.supported}
          onRevoke={filesystemGrants.revoke}
          onRefreshGrants={filesystemGrants.refresh}
          sessionBusy={streamingIndicator}
          workspaceScoped={approvalEnabled}
        />
      ) : null}
    </section>
  )
  const chat = (
    <SteerMarksContext.Provider value={steerMarks}>
      {view}
    </SteerMarksContext.Provider>
  )
  if (!asideAvailable) {
    return (
      <ProviderAccountsProvider value={providerAccounts}>
        {chat}
      </ProviderAccountsProvider>
    )
  }
  // The frame stays from the first render, so the panel arriving with the
  // first send does not remount the chat under it.
  return (
    <ProviderAccountsProvider value={providerAccounts}>
      <div
        className={`flex min-h-0 min-w-0 flex-1${asideSide === 'left' ? ' flex-row-reverse' : ''}`}
      >
        {chat}
        {asideEnabled ? (
          <>
            <SelectionToolbar read={readSelection} onAsk={askInSideChat} />
            <ChatAside
              conversation={conversation}
              side={asideSide}
              phone={phoneViewport}
              sheetOpen={asideSheetOpen}
              onSheetOpenChange={setAsideSheetOpen}
              request={asideRequest}
              hideRequest={asideHideSeq}
              observers={mergedObservers}
              observerEvents={observerEvents}
              observersListed={observersSnapshotSessionId === conversation.id}
              onDisposeObserver={handleDisposeObserver}
              landBlocked={worktreeInfo?.lifecycle === 'land-blocked'}
              pendingQuote={pendingQuote}
              onPendingQuoteChange={setPendingQuote}
              contextItems={contextItems.items}
              finishedChecklists={checklists.finished}
              itemCount={contextCount}
              engineSideChats={engineSideChats}
              onSideChatsChanged={contextItems.refresh}
              onShowInConversation={showInConversation}
              onVisibleChange={setAsideVisible}
              onJumpToMessage={(id) => {
                // A source outside the loaded history would leave the jump
                // pending until some later page happened to load it.
                if (messagesRef.current.some((message) => message.id === id)) {
                  setQuoteFocusId(id)
                }
              }}
              onAskAgent={askAgent}
            />
          </>
        ) : null}
      </div>
    </ProviderAccountsProvider>
  )
}
