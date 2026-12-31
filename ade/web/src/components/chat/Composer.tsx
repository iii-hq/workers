import { Loader2, Plus, Square, TriangleAlert, X } from '@iii-workers/icons'
import {
  $createParagraphNode,
  $createTextNode,
  $getNodeByKey,
  $getRoot,
  $getSelection,
  $isElementNode,
  $isNodeSelection,
  $isRangeSelection,
  COMMAND_PRIORITY_CRITICAL,
  COPY_COMMAND,
  CUT_COMMAND,
  type LexicalEditor,
  type LexicalNode,
  mergeRegister,
  PASTE_COMMAND,
} from 'lexical'
import { motion, useReducedMotion } from 'motion/react'
import {
  type ReactNode,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { PermissionButton } from '@/components/permissions/PermissionButton'
import { PermissionModePicker } from '@/components/permissions/PermissionModePicker'
import { PermissionNotePill } from '@/components/permissions/PermissionNotePill'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { uid } from '@/hooks/use-conversations'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import {
  type DraftAttachmentChange,
  mergeSyncedAttachments,
  restoredDraftAttachment,
} from '@/lib/attachments/draft-attachments'
import {
  attachmentsFromFiles,
  foldersNotice,
  formatMegabytes,
  MAX_ATTACHMENT_BYTES,
  splitOversized,
} from '@/lib/attachments/from-files'
import { withOwnNames } from '@/lib/attachments/names'
import { chipsInOrder, promptPieces } from '@/lib/attachments/placement'
import {
  attachmentsFromPromptClipboard,
  hasPromptOffsets,
  type PromptClipboardPayload,
  promptClipboardEntries,
  promptClipboardPayload,
  readPromptClipboard,
  writePromptClipboard,
} from '@/lib/attachments/prompt-clipboard'
import { requestsRule } from '@/lib/backend/acp-options'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import type { ProjectColor } from '@/lib/backend/projects'
import type { PermissionNote } from '@/lib/chat-permissions'
import {
  markComposerUsed,
  onComposerAttach,
  onComposerInsert,
  registerComposer,
} from '@/lib/composer-insert'
import type { FileMentionRef } from '@/lib/file-mention-token'
import type { FileSearchFn } from '@/lib/file-search'
import type { FunctionEntry } from '@/lib/functions'
import {
  ALL_HARNESS_CAPABILITIES,
  type HarnessCapabilities,
} from '@/lib/harnesses'
import { formatBinding, shortcutPlatform } from '@/lib/keybindings/bindings'
import type { MentionSearchContext } from '@/lib/mentions/types'
import { isInBar, OWN_BUTTON, useMessageBar } from '@/lib/message-bar'
import type { ProviderListEntry } from '@/lib/models-catalog'
import { type SendKey, sendBinding, useSendKey } from '@/lib/send-key'
import { cn } from '@/lib/utils'
import type {
  Attachment,
  ModelId,
  ModelOption,
  SpeedLevel,
  ThinkingLevel,
} from '@/types/chat'
import type { AgentInMenu } from './AgentProfilePicker'
import { AttachmentButton } from './AttachmentButton'
import { GENERIC_COMPOSER_PLACEHOLDER } from './agent-defaults'
import {
  AgentOptionsMenu,
  agentModeStandsOut,
} from './agent-options/AgentOptionsMenu'
import type { AgentOptionsHandle } from './agent-options/use-agent-options'
import { BankPicker } from './BankPicker'
import { SendGlyph } from './ChatGlyphs'
import { ChatSettingsSheet, type ChatSettingsStart } from './ChatSettingsSheet'
import { ComposerModelPicker } from './ComposerModelPicker'
import {
  type ComposerSubmitPayload,
  type ComposerWorkersHost,
  type HeldDropReason,
  MODELS_LOAD_WITHIN_MS,
  NO_MODEL_AFTER_MS,
} from './composer/host'
import { MicOrSend } from './composer/MicOrSend'
import {
  openQuietControl,
  QuietControlsContext,
  useQuietControls,
} from './composer/quiet-controls'
import { usePhoneFold } from './composer/use-phone-fold'
import { useRowFocus } from './composer/use-row-focus'
import { type FolderRequest, focusProjectControl } from './folder-request'
import { StarterPrompts } from './StarterPrompts'
import './conversation-design.css'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { composerCardClass } from './composer-chrome'
import { stageComposerHandoff } from './composer-handoff'
import {
  DirectoryPicker,
  type FolderPickerProps,
  type WorktreePickerOptions,
} from './DirectoryPicker'
import { LexicalShell, loadEditorText } from './LexicalShell'
import {
  $chipOffsetsInSelection,
  $insertAttachmentNodes,
  $isAttachmentNode,
  AttachmentNode,
  type AttachmentPlacement,
  attachmentIdOf,
} from './lexical/AttachmentNode'
import { ComposerAttachmentsContext } from './lexical/attachment-context'
import {
  $exportComposerMarkdown,
  $exportComposerMarkdownWithChips,
  $fillComposerMarkdown,
} from './lexical/composer-markdown'
import {
  $attachmentIdsInDraft,
  $fillPromptWithChips,
  $insertPromptWithChips,
} from './lexical/paste-prompt'
import { $insertWorkerMention } from './lexical/WorkerMentionNode'
import type { ProviderOptionSelection } from './model-picker/lib/types'
import type { HarnessChoice } from './model-picker/types'
import {
  type HistoryTarget,
  nextHistoryTarget,
  queuedTargetFor,
} from './queue-history'
import { mentionDroppedChat, useFileDrop } from './use-file-drop'
import { useModelChords } from './use-model-chords'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

const WIDE_TOOLBAR_QUERY = '(min-width: 640px)'

/** The chosen send key spelled for this keyboard: ↵, ⌘↵, ⌥↵ or ⇧↵. */
function sendShortcutLabel(sendKey: SendKey): string {
  const platform = shortcutPlatform()
  return formatBinding(sendBinding(sendKey), platform).join(
    platform === 'mac' ? '' : '+',
  )
}

function subscribeWideToolbar(onChange: () => void): () => void {
  if (typeof window.matchMedia !== 'function') return () => {}
  const query = window.matchMedia(WIDE_TOOLBAR_QUERY)
  query.addEventListener('change', onChange)
  return () => query.removeEventListener('change', onChange)
}

function readWideToolbar(): boolean {
  if (typeof window.matchMedia !== 'function') return true
  return window.matchMedia(WIDE_TOOLBAR_QUERY).matches
}

/**
 * Injected composer actions are stateful components (a microphone holds a
 * capture session), so they must mount once. The two toolbar layouts are
 * both in the DOM and only CSS hides one, so this slot mounts its children
 * in the layout that is currently visible and nothing in the other.
 */
function ComposerActionsSlot({
  layout,
  children,
}: {
  layout: 'narrow' | 'wide'
  children: ReactNode
}) {
  const wide = useSyncExternalStore(
    subscribeWideToolbar,
    readWideToolbar,
    () => true,
  )
  if (!children) return null
  const visible = wide ? layout === 'wide' : layout === 'narrow'
  return visible ? <>{children}</> : null
}

/** Round icon action button (send / queue / stop) at the composer's edge. */
const actionButtonClass = cn(
  'composer-action inline-flex size-11 shrink-0 items-center justify-center rounded-lg sm:size-10',
  // Idle → armed eases the fill in; the press itself is the spring below.
  'transition-[background-color,color,box-shadow] duration-200 ease-out',
  'disabled:opacity-40',
)

/** The send / stop button: Pressable's focus ring, with motion's press spring. */
const MotionPressable = motion.create(Pressable)

/** Send/stop is armed: inverted ink fill (light chip in dark mode), lifted. */
const actionReadyClass =
  'bg-primary text-primary-foreground shadow-[0_1px_2px_rgb(0_0_0/0.16),0_2px_8px_-2px_rgb(0_0_0/0.24)] hover:bg-primary/90'

/** Composer is empty: a quiet outlined chip that recedes into the surface. */
const actionIdleClass =
  'bg-transparent text-ink-faint ring-1 ring-edge ring-inset hover:bg-surface-hover hover:text-ink'

/** The action's press: a quick spring, a touch of give on hover. */
const actionPressVariants = {
  rest: { scale: 1 },
  hover: { scale: 1.06 },
  pressed: { scale: 0.96 },
}
const actionPressSpring = {
  type: 'spring',
  stiffness: 520,
  damping: 26,
  mass: 0.6,
} as const

interface PendingSubmit {
  text: string
  /** The person's Enter; false for an insert that asked to be sent. */
  own: boolean
  /** How many texts of pages waited already: they go first. */
  behind?: number
  /** When it began to wait. */
  since?: number
}

const WAITS_TO_SEND = 'Goes out as soon as the chat can send'

/** The project row chevron folds the editor away on phones. */
interface ComposerProps {
  model: ModelId | null
  modelOptions: ModelOption[]
  catalogLoading?: boolean
  /** Increment to open the visible model picker from an external CTA. */
  modelPickerOpenRequest?: number
  /** Goes up to open what is behind "+": the palette's "Chat options". */
  settingsRequest?: number
  /** What the picker then searches for (`/model opus`). */
  modelPickerOpenQuery?: string
  /** The model can't be changed now: a switch or the first read is under way. */
  modelLocked?: boolean
  /**
   * A side chat's lock (chat-projects §2.3.2): the model label with a lock
   * instead of the picker, and what a tap on it says.
   */
  lockedModel?: { label: string; hint: string }
  /**
   * Per-conversation permission mode (manual / auto / full). Owned by
   * the backend `approval_settings` scope; ChatView passes the loaded
   * value here. While loading, the picker disables.
   */
  permissionMode: PermissionMode
  permissionModeLoading?: boolean
  /**
   * Whether to render the manual/auto/full permission-mode picker. Hidden when
   * the optional approval-gate worker is absent (nothing to control). Defaults
   * to `true` so existing callers / Storybook keep the picker.
   */
  showPermissionMode?: boolean
  /**
   * What holds in a chat the mode above does not decide, shown in its place:
   * Claude Code's own mode, or that nothing asks.
   */
  permissionNote?: PermissionNote | null
  thinkingLevel: ThinkingLevel
  /** This chat's inference speed; shown for models that advertise a tier. */
  speed?: SpeedLevel
  /** Absent hides the Speed switch. */
  onSpeedChange?: (next: SpeedLevel) => void
  /** See `ComposerModelsHost.modelOptions`; `modelOptions` here is the catalog. */
  modelOptionChoices?: ProviderOptionSelection[]
  onModelOptionsChange?: (next: ProviderOptionSelection[]) => void
  modelOptionsError?: string | null
  /** Show the per-session working-directory picker (real backend only). */
  showWorkingDir?: boolean
  /** The working-directory picker's worker is still being probed: hold the
   *  picker's place, disabled, so its arrival moves nothing. */
  workingDirPending?: boolean
  workingDir?: string | null
  /** A new chat's "No project" choice in the folder picker; absent hides it. */
  workingDirNoProject?: { selected: boolean; onSelect: () => void }
  /** Show the memory bank picker (memory worker present, real backend). */
  showMemoryBank?: boolean
  /** This chat's memory bank; null = the worker's default bank. */
  memoryBank?: string | null
  onMemoryBankChange?: (next: string | null) => void
  /** An ACP agent's mode and other options for this chat; null hides them. */
  agentOptions?: AgentOptionsHandle | null
  /**
   * When true, the picker renders read-only. NOT set after the first send —
   * the working dir stays re-scopable mid-conversation (ChatView always
   * passes `false`); this exists for callers that want a genuinely locked
   * picker (e.g. an embedded/read-only surface).
   */
  workingDirLocked?: boolean
  /** What is wrong with the folder (gone, can't be reached): the row says it. */
  workingDirError?: string | null
  /** Stack default folder — pinned "default" row in the picker. */
  defaultWorkingDir?: string | null
  /** Worktrees tab in the picker (real backend + worktree worker only). */
  worktreePicker?: WorktreePickerOptions
  onModelChange: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  onWorkingDirChange?: (next: string) => void
  onThinkingLevelChange: (next: ThinkingLevel) => void
  onPermissionModeChange: (next: PermissionMode) => void
  onSubmit: (payload: ComposerSubmitPayload) => void
  onStop?: () => void
  /** A stop was requested and the server hasn't finalized the turn yet. */
  stopping?: boolean
  isStreaming?: boolean
  /**
   * When true, the editor stays unlocked while streaming: a submit queues the
   * message on the running turn (delivered when the stream ends) and the stop
   * button stays available. When false (mock backends), streaming locks the
   * editor as before.
   */
  queueWhileStreaming?: boolean
  /** External lock (e.g. harness not installed). Editor + send disabled. */
  blocked?: boolean
  /** Prevent sending without locking the editor (e.g. transcript hydration). */
  submitBlocked?: boolean
  /** Counts up when what a held send waited for did not happen (a model
   *  switch that failed): the send is off, its text stays in the editor. */
  dropHeld?: number
  /** A held send is off, because of `dropHeld`, because the chat came into a
   *  block that `holdSubmit` does not wait for, or because the composer went
   *  away. Say so: nothing went out. */
  onHeldDropped?: (why: HeldDropReason) => void
  /**
   * While true, a send that `submitBlocked` stops is held instead of ignored:
   * it goes as soon as the composer can send, unless the draft was changed
   * since. For a block that ends by itself, such as the transcript read of
   * a chat that has just opened, where an Enter would otherwise do nothing.
   */
  holdSubmit?: boolean
  /** A message before this one is still on its way. A text a page asks to send
   *  waits beside the draft then, not in the editor, where typing would call it
   *  off. */
  insertsWait?: boolean
  /**
   * Where inserts that send themselves wait beside a draft while the
   * composer cannot send. The host's, so a remount does not lose them.
   */
  heldSends?: { readonly current: string[] }
  /**
   * Claims a send someone already decided for this chat's draft (see
   * `sendDraftWhenReady`), answering the text it was decided for. Asked the
   * first time the composer can send; the draft goes only if it still holds
   * that text.
   */
  claimDraftSend?: () => string | undefined
  /** Placeholder while `blocked` is true. */
  blockedPlaceholder?: string
  /**
   * Hint while the editor is idle and empty — the selected profile's example
   * before the first message. Only ever a placeholder: it never becomes
   * draft text, and the editor keeps its `message composer` label.
   */
  idlePlaceholder?: string
  /**
   * The editor's accessible name when it is not the chat's own composer (a
   * side chat's: "Ask aside…"); default `message composer`.
   */
  inputLabel?: string
  /**
   * Put the caret in the editor on mount. The caller decides, because only it
   * knows whether focus is welcome: on a touch device it raises the on-screen
   * keyboard over the conversation, which is worse than aiming once.
   */
  autoFocus?: boolean
  /**
   * Take inserts, attachments and focus requests from other surfaces (on by
   * default). A side chat's composer turns it off: those belong to the main
   * chat.
   */
  externalInput?: boolean
  /** This composer's address on the insert bus (`lib/composer-insert`):
 with several chats open, an insert or a focus request reaches one
 composer only. Generated when absent. */
  composerId?: string
  /** The chat session this composer sends into: an insert addressed to that
      session (`host.chat.compose({ sessionId })`) reaches this composer. */
  sessionId?: string
  /** The session the draft's chips are stored under (their `attachmentId`):
      a copy names it so the chips can be fetched again in another tab. */
  attachmentSessionId?: string
  /** Shown at the top of the card, above attachments: a side chat's quote. */
  header?: ReactNode
  /**
   * On a phone, one row: settings (+, attachments included), the field and
   * send. For the side chat, where every line counts; the agent and model
   * pickers live in the settings sheet. Wider layouts are unchanged.
   */
  compact?: boolean
  /** Initial editor content (applied once on mount). */
  initialContent?: (editor: LexicalEditor) => void
  /**
   * Plain-text sugar for `initialContent` (applied once on mount): seeds the
   * editor AND the internal text state, so a restored draft submits without
   * requiring a keystroke first. Ignored when `initialContent` is given.
   */
  initialText?: string
  /**
   * Live text of the user's draft, fired on every editor change EXCEPT while
   * a queued message is being browsed/edited (that text is not the draft).
   * Powers the per-session draft persistence.
   */
  onTextChange?: (text: string) => void
  /** Initial attachment chips (applied once on mount). */
  initialAttachments?: Attachment[]
  /**
   * The live chip list, fired whenever it changes by a user gesture or a
   * submit — never while a queued message is being browsed (those chips are
   * not the draft). `reason` tells the per-session draft persistence whether
   * a vanished chip was removed by hand (release its stored bytes) or went
   * out on a message (keep them).
   */
  onAttachmentsChange?: (
    attachments: Attachment[],
    change: DraftAttachmentChange,
  ) => void
  /**
   * What the host has since learned about chips already in the composer: the
   * server id once a draft upload lands, the bytes and thumbnail once a
   * restored chip is hydrated. Folded into the matching chips by id; never
   * adds or removes one (the composer owns WHICH chips there are).
   */
  syncedAttachments?: Attachment[]
  /**
   * Injected toolbar actions rendered beside the attach button (the
   * `host.chat.registerComposerAction` slot), already built by the host.
   */
  composerActions?: ReactNode
  /** Starts dictation at the caret; see `ComposerWorkersHost.dictate`. */
  onDictate?: ComposerWorkersHost['dictate']
  /** Drawn by the box, so that its "+" can list the agent too. */
  agentPicker?: (inMenu?: AgentInMenu) => ReactNode
  /** Every harness, for the model picker (`ComposerModelsHost`). */
  harnessChoice?: HarnessChoice
  /** An agent profile sets model, effort and speed: the picker says so. */
  modelLockedReason?: string | null
  /** See `ComposerModelsHost.switching`. */
  modelSwitching?: boolean
  /**
   * The controls the conversation's harness takes (D10): without `model`
   * there is no model picker (unless another harness can be picked in it), without `effort` no effort slider, without
   * `attachments` no attach button. Absent = every control.
   */
  harnessControls?: HarnessCapabilities
  /** The conversation's harness: one other than iii lists its own `/` commands. */
  harness?: string
  /**
   * The model picker's groups when the list is not the chat context's (a
   * conversation on another harness, D15): that harness's providers, with
   * no provider setup (which configures iii's model layer).
   */
  modelProviders?: ProviderListEntry[]
  /** Starter prompts fill this composer without sending. */
  showSuggestions?: boolean
  /**
   * Injected per-session settings rendered beside the model picker (the
   * `host.chat.registerComposerControl` slot), already built by the host.
   */
  composerControls?: ReactNode
  /**
   * The same slot's `placement: 'project'` controls, rendered in the
   * working-directory strip right after the folder.
   */
  projectControls?: ReactNode
  /** The chat's project colour: the folder chip's folder wears it. */
  projectColor?: ProjectColor
  /**
   * Off once the chat has started (`shouldShowFolderRow`): the folder and
   * its branch are in the Context pane then.
   */
  folderRow?: boolean
  /** An ask from the palette to change the folder or the branch here. */
  folderRequest?: FolderRequest
  functionEntries?: FunctionEntry[]
  /**
   * File search under `workingDir` for the `@` / `#` menus. Absent (mock
   * backends, no shell) = the menus offer functions only.
   */
  searchFiles?: FileSearchFn
  /**
   * Where worker mention searches (`@kanban:…`) are asked from: this chat's
   * session and folder.
   */
  mentionContext?: MentionSearchContext
  /**
   * The title of a chat dragged in from the chat list; `undefined` for one
   * that is not known. Absent = no chat can be dropped here.
   */
  chatTitle?: (id: string) => string | undefined
  /**
   * Open a mentioned file where it can be read (the shell explorer, on the
   * referenced lines) when its pill is clicked. Absent = clicking a pill
   * only selects it.
   */
  onOpenFileMention?: (ref: FileMentionRef) => void
  /**
   * Queued messages the composer can browse+edit with ↑/↓, oldest→newest.
   * Browsing into one reserves it (`onReserveQueued`): the host takes it
   * out of the queue so it cannot go to the agent mid-edit. When set
   * alongside `onEditQueued`, ↑/↓ cycle.
   */
  queuedForEdit?: Array<{ id: string; text: string; attachments: Attachment[] }>
  /**
   * Submit while browsing a queued message: send the edit with the new text
   * + attachments, or remove the message when the payload is `null`
   * (submitting an emptied composer). Given its id.
   */
  onEditQueued?: (
    id: string,
    payload: { text: string; attachments: Attachment[] } | null,
  ) => void
  /**
   * Browsing reached this queued message: take it out of the queue. Resolves
   * `false` when it had already gone to the agent — the composer then drops
   * its copy rather than send the message twice.
   */
  onReserveQueued?: (id: string) => Promise<boolean>
  /** Browsing left this queued message unchanged: put it back in the queue. */
  onReleaseQueued?: (id: string) => void
  /**
   * The composer is unmounting while it holds a browsed queued message (with
   * whatever the person typed): the host keeps it so the only copy is not lost.
   */
  onAbandonQueued?: (
    id: string,
    payload: { text: string; attachments: Attachment[] },
  ) => void
  /** Which queued message is being browsed (`null` = live draft), for highlight. */
  onBrowseChange?: (id: string | null) => void
  /**
   * Load this queued message for editing (the strip's Edit). A new `nonce`
   * is a new request; it is ignored while the draft holds the person's own
   * text.
   */
  editQueuedRequest?: { id: string; nonce: number }
}

/** `attachment` without a place in words: any it had was another text's. */
function withoutOffset({ offset, ...attachment }: Attachment): Attachment {
  void offset
  return attachment
}

/**
 * The chips in the order they stand in the draft, each with its place in
 * `text`, the trimmed draft a send carries (`lib/attachments/placement`),
 * measured where each chip sits in the editor. One it cannot place (inside a
 * code block, or the draft changed under the measure) goes last and without a
 * place, and its reference after the words.
 */
function chipsPlacedIn(
  editor: LexicalEditor | null,
  attachments: readonly Attachment[],
  text: string,
): Attachment[] {
  const bare = attachments.map(withoutOffset)
  if (!editor || bare.length === 0) return bare
  const measured = editor
    .getEditorState()
    .read(() => $exportComposerMarkdownWithChips())
  if (measured.text.trim() !== text) return bare
  const lead = measured.text.length - measured.text.trimStart().length
  // The first place of a chip that stands twice.
  const at = new Map(
    [...measured.chips]
      .reverse()
      .map(({ id, offset }) => [
        id,
        Math.min(Math.max(offset - lead, 0), text.length),
      ]),
  )
  return chipsInOrder(
    bare,
    measured.chips.map(({ id }) => id),
  ).map((a) => {
    const offset = at.get(a.id)
    return offset === undefined || text === '' ? a : { ...a, offset }
  })
}

export function Composer({
  model,
  modelOptions,
  catalogLoading,
  modelPickerOpenRequest,
  settingsRequest,
  modelPickerOpenQuery,
  modelLocked,
  lockedModel,
  permissionMode,
  permissionModeLoading,
  showPermissionMode = true,
  permissionNote,
  thinkingLevel,
  speed,
  onSpeedChange,
  modelOptionChoices,
  onModelOptionsChange,
  modelOptionsError,
  showWorkingDir,
  workingDirPending = false,
  workingDirNoProject,
  workingDir,
  showMemoryBank,
  memoryBank,
  onMemoryBankChange,
  agentOptions,
  workingDirLocked,
  workingDirError,
  defaultWorkingDir,
  worktreePicker,
  onModelChange,
  onWorkingDirChange,
  onThinkingLevelChange,
  onPermissionModeChange,
  onSubmit,
  onStop,
  stopping,
  isStreaming,
  queueWhileStreaming,
  blocked,
  submitBlocked,
  holdSubmit,
  insertsWait,
  dropHeld,
  onHeldDropped,
  heldSends,
  claimDraftSend,
  blockedPlaceholder = 'chat unavailable…',
  idlePlaceholder = GENERIC_COMPOSER_PLACEHOLDER,
  inputLabel,
  autoFocus,
  externalInput = true,
  composerId: composerIdProp,
  sessionId,
  attachmentSessionId,
  header,
  compact = false,
  initialContent,
  initialText,
  onTextChange,
  initialAttachments,
  onAttachmentsChange,
  syncedAttachments,
  composerActions,
  onDictate,
  agentPicker,
  harnessChoice,
  modelLockedReason,
  modelSwitching,
  harnessControls = ALL_HARNESS_CAPABILITIES,
  harness,
  modelProviders,
  showSuggestions = false,
  composerControls,
  projectControls,
  projectColor,
  folderRow = true,
  folderRequest,
  functionEntries,
  searchFiles,
  mentionContext,
  chatTitle,
  onOpenFileMention,
  queuedForEdit,
  onEditQueued,
  onReserveQueued,
  onReleaseQueued,
  onAbandonQueued,
  onBrowseChange,
  editQueuedRequest,
}: ComposerProps) {
  const [attachments, setAttachmentsState] = useState<Attachment[]>(() =>
    (initialAttachments ?? []).map(withoutOffset),
  )
  // Ref mirror so handlers compute the next list synchronously (and report it
  // once) instead of reporting from inside a state updater, which StrictMode
  // runs twice.
  const attachmentsRef = useRef<Attachment[]>(attachments)
  const setAttachments = useCallback((next: Attachment[]) => {
    attachmentsRef.current = next
    setAttachmentsState(next)
  }, [])
  const [clearToken, setClearToken] = useState(0)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [settingsPage, setSettingsPage] =
    useState<ChatSettingsStart>('settings')
  const openSettings = useCallback((page: ChatSettingsStart) => {
    setSettingsPage(page)
    setSettingsOpen(true)
  }, [])
  const handledSettingsRequest = useRef(settingsRequest)
  useEffect(() => {
    if (handledSettingsRequest.current === settingsRequest) return
    handledSettingsRequest.current = settingsRequest
    openSettings('settings')
  }, [settingsRequest, openSettings])
  const mobileLayout = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const sendKey = useSendKey()
  const workingDirShown = Boolean(
    (showWorkingDir || workingDirPending) && onWorkingDirChange,
  )
  const lexicalEditorRef = useRef<LexicalEditor | null>(null)
  // The draft a send waits for, as the editor writes it: an Enter held by
  // `holdSubmit`, or an insert that asked to be sent. A draft changed since
  // is the person's again, and only they send it.
  const pendingSubmitRef = useRef<PendingSubmit | null>(null)
  // Texts of pages that wait beside the draft.
  const ownHeldSendsRef = useRef<string[]>([])
  const heldSendsRef = heldSends ?? ownHeldSendsRef
  // The person's own send that waits, for the button to show it.
  const [waits, setWaits] = useState(false)
  const setPending = useCallback((next: PendingSubmit | null) => {
    pendingSubmitRef.current = next
    setWaits(next?.own === true)
  }, [])
  const textRef = useRef(initialContent ? '' : (initialText ?? ''))
  /* Boolean mirror of "the editor holds text": the action button swaps on
 the empty↔non-empty transition, and state updates for an unchanged
 boolean bail out — so plain typing still never re-renders the tree. */
  const [hasText, setHasText] = useState(
    () => textRef.current.trim().length > 0,
  )

  // One-shot mount initializer: seed the editor with the restored draft text.
  // Runs inside Lexical's initial-state update, so $-functions apply directly.
  // biome-ignore lint/correctness/useExhaustiveDependencies: mount-only initializer, matching LexicalShell's one-shot initialConfig semantics.
  const resolvedInitialContent = useMemo(() => {
    const chips = initialAttachments ?? []
    const seedText = initialContent
      ? initialContent
      : initialText
        ? // The draft was saved as composer markdown, so its lists and code
          // blocks come back as the blocks they were.
          () => $fillComposerMarkdown(initialText)
        : undefined
    if (chips.length === 0) return seedText
    // A message that could not be sent knows where its chips sat.
    if (initialText && chips.some((a) => a.offset !== undefined)) {
      return () => $fillPromptWithChips(initialText, chips)
    }
    // Restored chips lead the draft: where they sat in the text is not
    // kept, and the head is where the eye looks for them.
    return (editor: LexicalEditor) => {
      seedText?.(editor)
      $insertAttachmentNodes(chips, 'start')
    }
  }, [])

  // The places were for this mount only: the text can change from here on.
  // biome-ignore lint/correctness/useExhaustiveDependencies: mount-only, like the initializer above.
  useEffect(() => {
    if (!initialAttachments?.some((a) => a.offset !== undefined)) return
    onAttachmentsChange?.(attachmentsRef.current, { reason: 'hydrate' })
  }, [])

  // ↑/↓ browse the queued messages for editing. `browseId` is the message the
  // editor currently holds (null = a live draft). Browsing into a message
  // reserves it with the host (it leaves the queue while it is edited);
  // browsing away unchanged releases it. The ref mirror gates `onTextChange`
  // synchronously: `setBrowse` runs before the loaded text echoes back
  // through the editor's change event, so browsed queue text is never
  // reported as the live draft.
  const [browseId, setBrowseId] = useState<string | null>(null)
  const browseIdRef = useRef<string | null>(null)
  // Bumped on every browse change, so a reservation answer is matched to the
  // browse that asked for it, not just to a row id a later ↑ may share.
  const browseTokenRef = useRef(0)
  // The browsed message as it was put into the editor.
  const loadedRef = useRef<HistoryTarget | null>(null)
  const setBrowse = useCallback(
    (id: string | null) => {
      browseTokenRef.current += 1
      browseIdRef.current = id
      setPending(null)
      setBrowseId(id)
      onBrowseChange?.(id)
    },
    [onBrowseChange, setPending],
  )

  // The browsed message already went to the agent: the copy here would only
  // be sent a second time, so the editor goes back to a blank draft. An edit
  // whose Enter waits is the host's to keep, as if it had gone right away.
  const dropBrowsed = useCallback(() => {
    const id = browseIdRef.current
    const text = textRef.current.trim()
    const files = attachmentsRef.current
    const loaded = loadedRef.current
    const changed =
      text !== loaded?.text.trim() ||
      files.length !== loaded.attachments.length ||
      files.some((file, i) => file.id !== loaded.attachments[i].id)
    if (id !== null && changed && pendingSubmitRef.current?.own) {
      const placed = chipsPlacedIn(lexicalEditorRef.current, files, text)
      onEditQueued?.(
        id,
        text || files.length > 0 ? { text, attachments: placed } : null,
      )
    }
    textRef.current = ''
    setHasText(false)
    setAttachments([])
    setBrowse(null)
    setClearToken((t) => t + 1)
  }, [setAttachments, setBrowse, onEditQueued])

  // The message being browsed left the queue without this composer sending
  // it: it drained into the chat. The host keeps a browsed message's row
  // until its edit settles, so leaving means delivered.
  useEffect(() => {
    if (browseId !== null && !queuedForEdit?.some((m) => m.id === browseId)) {
      dropBrowsed()
    }
  }, [queuedForEdit, browseId, dropBrowsed])

  // Unmounting mid-edit (another chat, a remount): a reserved message lives
  // only in this editor, so it goes to the host rather than vanish.
  const onAbandonQueuedRef = useRef(onAbandonQueued)
  onAbandonQueuedRef.current = onAbandonQueued
  useEffect(
    () => () => {
      const id = browseIdRef.current
      if (id === null) return
      onAbandonQueuedRef.current?.(id, {
        text: textRef.current.trim(),
        attachments: attachmentsRef.current,
      })
    },
    [],
  )
  // A send that waits is off when another box takes this one's place: the
  // draft is that one's then.
  const onHeldDroppedRef = useRef(onHeldDropped)
  onHeldDroppedRef.current = onHeldDropped
  useLayoutEffect(
    () => () => {
      // Of an edited message of the queue `onAbandonQueued` says it (above).
      if (pendingSubmitRef.current?.own && browseIdRef.current === null) {
        onHeldDroppedRef.current?.('replaced')
      }
    },
    [],
  )

  // Apply the pure ↑/↓ decision (see queue-history): load the chosen message
  // (returning its text for LexicalShell to insert) or return null to let the
  // arrow move the caret.
  const loadHistoryTarget = useCallback(
    (next: HistoryTarget): string => {
      const target = next.id
      // Only a pristine message navigates (see queue-history: text and
      // chips), so leaving one means it is unchanged: it goes back to the
      // queue.
      if (browseId !== null && browseId !== target) onReleaseQueued?.(browseId)
      setBrowse(target)
      loadedRef.current = next
      const browseToken = browseTokenRef.current
      setAttachments(next.attachments)
      textRef.current = next.text
      setHasText(next.text.trim().length > 0)
      // The shell loads the text when this returns; the chips go in after
      // it, at the head of the loaded message.
      const chips = next.attachments
      if (chips.length > 0) {
        queueMicrotask(() => {
          lexicalEditorRef.current?.update(() => {
            $insertAttachmentNodes(chips, 'start')
          })
        })
      }
      if (target !== null && onReserveQueued) {
        void onReserveQueued(target).then((reserved) => {
          if (reserved || browseTokenRef.current !== browseToken) return
          dropBrowsed()
        })
      }
      return next.text
    },
    [
      browseId,
      setBrowse,
      setAttachments,
      onReserveQueued,
      onReleaseQueued,
      dropBrowsed,
    ],
  )

  const handleHistoryNav = useCallback(
    (direction: 'up' | 'down'): string | null => {
      const result = nextHistoryTarget(
        queuedForEdit ?? [],
        browseId,
        textRef.current,
        direction,
        attachmentsRef.current,
      )
      if (result.kind === 'noop') return null
      return loadHistoryTarget(result.target)
    },
    [queuedForEdit, browseId, loadHistoryTarget],
  )

  // The queued strip's Edit: the same load as ↑, straight to that message,
  // and only from an editor holding nothing of the person's own. A draft in
  // progress keeps the focus and stays as it is.
  const lastEditRequestRef = useRef(editQueuedRequest?.nonce)
  useEffect(() => {
    if (!editQueuedRequest) return
    if (lastEditRequestRef.current === editQueuedRequest.nonce) return
    lastEditRequestRef.current = editQueuedRequest.nonce
    const editor = lexicalEditorRef.current
    if (!editor) return
    const result = queuedTargetFor(
      queuedForEdit ?? [],
      browseId,
      textRef.current,
      editQueuedRequest.id,
      attachmentsRef.current,
    )
    if (result.kind === 'load') {
      loadEditorText(editor, loadHistoryTarget(result.target))
    }
    editor.focus()
  }, [editQueuedRequest, queuedForEdit, browseId, loadHistoryTarget])

  // Every gesture-driven change goes through here so the host hears about it
  // exactly once, with its reason. Browsed queue chips are not the draft, so
  // the report is gated the same way `onTextChange` is.
  const updateAttachments = useCallback(
    (next: Attachment[], change: DraftAttachmentChange) => {
      setAttachments(next)
      setPending(null)
      if (browseIdRef.current === null) onAttachmentsChange?.(next, change)
    },
    [setAttachments, onAttachmentsChange, setPending],
  )

  // The narrowest panes and a phone's one line have the model in the settings
  // sheet only: a request to open it opens that.
  const oneLineRef = useRef(false)
  const pickerRequestRef = useRef(modelPickerOpenRequest)
  useEffect(() => {
    if (pickerRequestRef.current === modelPickerOpenRequest) return
    pickerRequestRef.current = modelPickerOpenRequest
    const pickers = [
      ...(shell.current?.querySelectorAll('.composer-mobile-model') ?? []),
    ]
    const hidden =
      oneLineRef.current ||
      pickers.some((picker) => getComputedStyle(picker).display === 'none')
    const toolbar = shell.current?.querySelector('.composer-mobile-toolbar')
    if (hidden && toolbar && getComputedStyle(toolbar).display !== 'none') {
      openSettings('settings')
    }
  }, [modelPickerOpenRequest, openSettings])
  const inputDisabled = blocked || (isStreaming && !queueWhileStreaming)
  const submitDisabled = inputDisabled || submitBlocked
  // Turn options are frozen on the running turn; changing them mid-stream
  // would silently not apply, so the pickers stay locked while streaming.
  const optionsDisabled = isStreaming || blocked
  // With harnesses to look at the picker opens during a turn too, and says
  // why nothing in it can be changed.
  const modelPaused =
    isStreaming && !blocked && harnessChoice
      ? 'Wait for the current turn to finish.'
      : null

  // The list of models still loads: there is one to send with in a moment.
  const modelToCome = !model && Boolean(catalogLoading)
  // The Enter that waits for it, as in `pendingSubmitRef`, which can hold
  // other sends as well.
  const [waitsForModel, setWaitsForModel] = useState<PendingSubmit | null>(null)
  const giveUpOnModelRef = useRef(false)
  // Before the effects that send: a send that is off must not go out in the
  // same moment the chat can send again.
  const dropped = useRef(dropHeld)
  useEffect(() => {
    const failed = dropped.current !== dropHeld
    dropped.current = dropHeld
    if (!pendingSubmitRef.current?.own) return
    if (!failed && (!submitDisabled || holdSubmit)) return
    setPending(null)
    onHeldDropped?.(failed ? 'failed' : 'blocked')
  }, [dropHeld, submitDisabled, holdSubmit, onHeldDropped, setPending])

  const handleSubmit = useCallback(() => {
    // An edit goes back to the queue, which has its model.
    const wait = modelToCome && browseId === null && !giveUpOnModelRef.current
    if (submitDisabled || wait) {
      // A block that ends by itself, like a chat still loading or the models
      // still being read: the send is held and goes the moment it can (the
      // pending-send effect below), its text left in the editor until then.
      if (
        (holdSubmit || !submitDisabled) &&
        (browseId !== null || textRef.current.trim() || attachments.length > 0)
      ) {
        // Not `textRef`: a restored draft can be spelled otherwise.
        const text =
          lexicalEditorRef.current?.read(() => $exportComposerMarkdown()) ??
          textRef.current
        // Pressed again on the same words, it waits no longer for that.
        const before = pendingSubmitRef.current
        if (before?.own && before.text === text) return
        const pending: PendingSubmit = {
          text,
          own: true,
          behind: heldSendsRef.current.length,
          since: Date.now(),
        }
        setPending(pending)
        if (wait) setWaitsForModel(pending)
      }
      return
    }
    setPending(null)
    const text = textRef.current.trim()
    const empty = !text && attachments.length === 0
    // Each chip carries where it sits in the words, so the message keeps it.
    const placed = chipsPlacedIn(lexicalEditorRef.current, attachments, text)
    // Editing a queued message: send the edit (or remove the message when
    // emptied) through the host, not as a fresh send. A blank live composer
    // is a no-op.
    if (browseId !== null) {
      onEditQueued?.(browseId, empty ? null : { text, attachments: placed })
      setBrowse(null)
    } else {
      if (empty) return
      // Where the words are now: the sent bubble forms out of this spot
      // (composer-handoff). The first block of the draft is the measure, so
      // a long draft starts from its first line, not its whole box.
      const words = shell.current?.querySelector<HTMLElement>(
        '.composer-editor > :first-child',
      )
      const rect = words?.getBoundingClientRect()
      stageComposerHandoff(
        rect && rect.width > 0
          ? {
              left: rect.left,
              top: rect.top,
              width: rect.width,
              height: rect.height,
            }
          : null,
      )
      onSubmit({ text, attachments: placed })
    }
    textRef.current = ''
    setHasText(false)
    // The submitted text is no longer a draft; report the clear even if the
    // editor-clear update below is tag-filtered by the change plugin.
    onTextChange?.('')
    // Same for the chips — and say WHY they went, so the draft store does not
    // mistake a send for the user throwing them away. `setBrowse(null)` above
    // means this always reports (the browse gate below is open).
    updateAttachments([], { reason: browseId !== null ? 'edit' : 'submit' })
    setClearToken((t) => t + 1)
  }, [
    submitDisabled,
    modelToCome,
    holdSubmit,
    heldSendsRef,
    attachments,
    onSubmit,
    browseId,
    onEditQueued,
    setBrowse,
    onTextChange,
    updateAttachments,
    setPending,
  ])

  // A draft whose send was decided before the chat opened goes the moment
  // the composer can send it — with a model, or the send would be refused
  // after the editor was already cleared. The editor reports no change for
  // its seeded text, so a different text means the user edited the draft
  // meanwhile: it is theirs to send.
  useEffect(() => {
    if (submitDisabled || !model) return
    const decided = claimDraftSend?.()
    if (decided?.trim() && decided === textRef.current) handleSubmit()
  }, [submitDisabled, model, claimDraftSend, handleSubmit])

  // Files over the size limit never become chips: they would only fail at
  // send, after the message is in the transcript. What was turned away, and
  // why, shows at the top of the card until the next attach or a dismiss.
  const [attachNotice, setAttachNotice] = useState<string | null>(null)
  const addChips = useCallback(
    (fit: Attachment[], placement: AttachmentPlacement = 'caret') => {
      if (fit.length === 0) return
      const next = withOwnNames(fit, attachmentsRef.current)
      updateAttachments([...attachmentsRef.current, ...next], {
        reason: 'attach',
      })
      // The chips go into the draft where the caret is (the toolbar's
      // pointerdown is cancelled, so it is still there), or at its end.
      lexicalEditorRef.current?.update(() => {
        $insertAttachmentNodes(next, placement)
      })
    },
    [updateAttachments],
  )
  const handleAttach = useCallback(
    (picked: Attachment[], placement?: AttachmentPlacement) => {
      if (picked.length === 0) return
      const { fit, notice } = splitOversized(picked)
      setAttachNotice(notice)
      addChips(fit, placement)
    },
    [addChips],
  )

  // The chips in the editor and the list here are one thing seen twice.
  // A chip the editor loses (Backspace on it, its X, a cut) leaves the list;
  // one it gets back (undo, paste) returns from the graveyard with its
  // bytes; a chip pasted in from somewhere else, which the list never knew,
  // is a stray and goes. Clearing on send destroys nodes for chips already
  // reported as sent, which the list no longer holds, so nothing fires.
  const graveyardRef = useRef(new Map<string, Attachment>())
  // Chips a positioned paste put into the words before their bytes came:
  // not strays, but not in the list yet either (see the paste below).
  const pendingPasteRef = useRef(new Set<string>())
  const updateAttachmentsRef = useRef(updateAttachments)
  updateAttachmentsRef.current = updateAttachments
  useEffect(() => {
    const editor = lexicalEditorRef.current
    if (!editor) return
    return editor.registerMutationListener(
      AttachmentNode,
      (mutations, { prevEditorState }) => {
        const removed: string[] = []
        const created: Array<{ key: string; id: string }> = []
        const state = editor.getEditorState()
        for (const [key, kind] of mutations) {
          if (kind === 'destroyed') {
            const id = attachmentIdOf(prevEditorState, key)
            if (id) removed.push(id)
          } else if (kind === 'created') {
            const id = attachmentIdOf(state, key)
            if (id) created.push({ key, id })
          }
        }
        const createdIds = new Set(created.map((entry) => entry.id))
        let next = attachmentsRef.current
        let dropped = false
        for (const id of removed) {
          if (createdIds.has(id)) continue
          const chip = next.find((a) => a.id === id)
          if (!chip) continue
          graveyardRef.current.set(id, chip)
          next = next.filter((a) => a.id !== id)
          dropped = true
        }
        if (dropped) updateAttachmentsRef.current(next, { reason: 'remove' })
        const restored: Attachment[] = []
        const strays: string[] = []
        for (const { key, id } of created) {
          if (
            next.some((a) => a.id === id) ||
            restored.some((a) => a.id === id)
          ) {
            continue
          }
          const chip = graveyardRef.current.get(id)
          if (chip) {
            graveyardRef.current.delete(id)
            // A queued message's files are not released: they keep theirs.
            restored.push(
              browseIdRef.current === null
                ? restoredDraftAttachment(chip)
                : chip,
            )
          } else if (!pendingPasteRef.current.has(id)) {
            strays.push(key)
          }
        }
        if (restored.length > 0) {
          updateAttachmentsRef.current(
            [...next, ...withOwnNames(restored, next)],
            { reason: 'attach' },
          )
        }
        if (strays.length > 0) {
          editor.update(() => {
            for (const key of strays) $getNodeByKey(key)?.remove()
          })
        }
      },
      { skipInitialization: true },
    )
  }, [])

  // Ids and bytes learned about chips after they were attached (see the
  // prop). Merging by id keeps the composer's list authoritative: a chip the
  // user removed in the meantime is simply not there to patch.
  useEffect(() => {
    if (!syncedAttachments) return
    const next = mergeSyncedAttachments(
      attachmentsRef.current,
      syncedAttachments,
    )
    if (next !== attachmentsRef.current) setAttachments(next)
  }, [syncedAttachments, setAttachments])

  // A prompt copied or cut from the draft takes its chips along: the words
  // go as Lexical writes them, and the chips in the selection go beside
  // them as a prompt entry (`lib/attachments/prompt-clipboard`), each with
  // its place in those words. Pasting one — from here, another chat, or a
  // sent message's Copy — writes the words at the caret with a fresh chip
  // for each file where it sat in them; the chips show once their bytes
  // are back. An entry without places attaches the files as before and
  // leaves the words to ComposerPastePlugin. CRITICAL and never claiming
  // the copy, so Lexical's own handling still runs after.
  const attachmentSessionIdRef = useRef(attachmentSessionId)
  attachmentSessionIdRef.current = attachmentSessionId
  const inputDisabledRef = useRef(inputDisabled)
  inputDisabledRef.current = inputDisabled
  const handleAttachRef = useRef(handleAttach)
  handleAttachRef.current = handleAttach
  useEffect(() => {
    const editor = lexicalEditorRef.current
    if (!editor) return
    const onCopy = (event: ClipboardEvent | KeyboardEvent | null) => {
      if (!(event instanceof ClipboardEvent) || !event.clipboardData) {
        return false
      }
      const selection = $getSelection()
      const nodes =
        $isRangeSelection(selection) || $isNodeSelection(selection)
          ? selection.getNodes()
          : []
      const ids = new Set(
        nodes.filter($isAttachmentNode).map((node) => node.getId()),
      )
      const offsets = $isRangeSelection(selection)
        ? $chipOffsetsInSelection(selection)
        : null
      const chips = attachmentsRef.current
        .filter((a) => ids.has(a.id))
        .map((a) => {
          const offset = offsets?.get(a.id)
          return offset === undefined
            ? withoutOffset(a)
            : { ...withoutOffset(a), offset }
        })
      const payload = promptClipboardPayload(
        chips,
        attachmentSessionIdRef.current,
      )
      if (payload) writePromptClipboard(event.clipboardData, payload)
      return false
    }
    const onPaste = (event: ClipboardEvent | InputEvent | KeyboardEvent) => {
      if (!(event instanceof ClipboardEvent)) return false
      const payload = readPromptClipboard(event.clipboardData)
      if (!payload || inputDisabledRef.current) return false
      const words = event.clipboardData?.getData('text/plain') ?? ''
      if (words && hasPromptOffsets(payload) && pastePlaced(payload, words)) {
        event.preventDefault()
        return true
      }
      // Into an empty draft the chips lead, as they sat above the words of
      // the message they came from; into a draft in progress, at the caret.
      const placement: AttachmentPlacement =
        textRef.current.trim() === '' && attachmentsRef.current.length === 0
          ? 'start'
          : 'caret'
      void attachmentsFromPromptClipboard(payload).then((chips) => {
        handleAttachRef.current(chips, placement)
      })
      // Chips alone carry no words: claim the paste, or Lexical would paste
      // copies of the chip nodes themselves.
      if (!event.clipboardData?.getData('text/plain')) {
        event.preventDefault()
        return true
      }
      return false
    }
    // The words go in now with a chip at each file's place, drawn once the
    // file is back (`settlePasted`); a caret in a code block, or none,
    // leaves the paste to the path above.
    const pastePlaced = (payload: PromptClipboardPayload, words: string) => {
      const ids = payload.attachments.map(() => uid())
      for (const id of ids) pendingPasteRef.current.add(id)
      const placed = $insertPromptWithChips(
        promptPieces(
          words,
          payload.attachments.map((a) => a.offset),
        ),
        (index) => ({
          id: ids[index],
          name: payload.attachments[index].name,
          type: payload.attachments[index].type,
        }),
      )
      if (!placed) {
        for (const id of ids) pendingPasteRef.current.delete(id)
        return false
      }
      void promptClipboardEntries(payload).then((found) =>
        settlePasted(ids, found),
      )
      return true
    }
    // Each pasted chip whose file came back joins the list under its id, if
    // it is still in the words; one whose file is gone leaves them.
    const settlePasted = (
      ids: readonly string[],
      found: ReadonlyArray<Attachment | null>,
    ) => {
      let present = new Set<string>()
      editor.update(() => {
        present = $attachmentIdsInDraft()
        const lost = new Set(ids.filter((_, i) => !found[i]))
        if (lost.size === 0) return
        const remove = (node: LexicalNode) => {
          if ($isAttachmentNode(node)) {
            if (lost.has(node.getId())) node.remove()
          } else if ($isElementNode(node)) {
            node.getChildren().forEach(remove)
          }
        }
        remove($getRoot())
      })
      for (const id of ids) pendingPasteRef.current.delete(id)
      const back = ids.flatMap((id, i) => {
        const chip = found[i]
        return chip && present.has(id) ? [{ ...chip, id }] : []
      })
      if (back.length === 0) return
      const kept = attachmentsRef.current
      updateAttachmentsRef.current([...kept, ...withOwnNames(back, kept)], {
        reason: 'attach',
      })
    }
    return mergeRegister(
      editor.registerCommand(COPY_COMMAND, onCopy, COMMAND_PRIORITY_CRITICAL),
      editor.registerCommand(CUT_COMMAND, onCopy, COMMAND_PRIORITY_CRITICAL),
      editor.registerCommand(PASTE_COMMAND, onPaste, COMMAND_PRIORITY_CRITICAL),
    )
  }, [])

  const attachFiles = useCallback(
    async (files: File[], folders: readonly string[] = []) => {
      const { fit, notice } = splitOversized(files)
      // Before the files are read: one that takes long would come back to a
      // notice about what was dropped since.
      const said = [notice, foldersNotice(folders)].filter(Boolean).join(' ')
      setAttachNotice(said || null)
      if (fit.length > 0) addChips(await attachmentsFromFiles(fit))
    },
    [addChips],
  )
  const generatedComposerId = useId()
  const composerId = composerIdProp ?? generatedComposerId
  // One of the chats outside text can be handed to while it is mounted.
  useEffect(
    () => (externalInput ? registerComposer(composerId, sessionId) : undefined),
    [composerId, externalInput, sessionId],
  )
  useEffect(
    () =>
      externalInput
        ? onComposerAttach((files) => void attachFiles(files), composerId)
        : undefined,
    [attachFiles, externalInput, composerId],
  )

  // An insert that asked to be sent goes out on its own, past the editor: it
  // is nobody's draft. While the composer cannot send, it waits in an empty
  // editor, where the person sees it, or beside the draft they are writing.
  // Behind a message that is on its way it always waits beside the draft.
  const insertsWaitRef = useRef(insertsWait)
  insertsWaitRef.current = insertsWait
  const sendNowRef = useRef<((text: string) => void) | null>(null)
  sendNowRef.current =
    submitDisabled || !model
      ? null
      : (text) => onSubmit({ text, attachments: [] })
  useEffect(() => {
    if (!externalInput) return
    return onComposerInsert(({ text, submit }) => {
      if (!submit) return
      if (sendNowRef.current) {
        sendNowRef.current(text)
        return
      }
      const editor = lexicalEditorRef.current
      const drafting =
        browseIdRef.current !== null ||
        attachmentsRef.current.length > 0 ||
        editor?.read(
          () =>
            $exportComposerMarkdown().trim() !== '' ||
            $attachmentIdsInDraft().size > 0,
        )
      // One waits beside the draft already: this one goes after it.
      const behind = insertsWaitRef.current || heldSendsRef.current.length > 0
      if (!editor || drafting || behind) {
        heldSendsRef.current.push(text)
        return
      }
      editor.update(
        () => {
          // As text, not read as markdown: it goes out as it was given.
          const paragraph = $createParagraphNode()
          $getRoot()
            .clear()
            .append(paragraph.append($createTextNode(text)))
          paragraph.selectEnd()
        },
        { discrete: true },
      )
      setPending({
        text: editor.read(() => $exportComposerMarkdown()),
        own: false,
      })
    }, composerId)
  }, [externalInput, composerId, heldSendsRef, setPending])
  // No model came for the Enter that waits: it goes the usual way, which says
  // so. Not at once after the list has loaded, as the chat takes its model a
  // moment later; and a list that never loads is not waited for forever.
  const handleSubmitRef = useRef(handleSubmit)
  handleSubmitRef.current = handleSubmit
  useEffect(() => {
    if (waitsForModel === null || submitDisabled) return
    if (model) {
      setWaitsForModel(null)
      return
    }
    const timer = setTimeout(
      () => {
        setWaitsForModel(null)
        if (pendingSubmitRef.current !== waitsForModel) return
        giveUpOnModelRef.current = true
        handleSubmitRef.current()
        giveUpOnModelRef.current = false
      },
      catalogLoading
        ? Math.max(
            NO_MODEL_AFTER_MS,
            MODELS_LOAD_WITHIN_MS -
              (Date.now() - (waitsForModel.since ?? Date.now())),
          )
        : NO_MODEL_AFTER_MS,
    )
    return () => clearTimeout(timer)
  }, [waitsForModel, submitDisabled, model, catalogLoading])
  // A send that arrived while the composer could not send (a chat pane just
  // opened again, its session still loading; an Enter held by `holdSubmit`)
  // goes the moment it can.
  useEffect(() => {
    if (submitDisabled) return
    const pending = pendingSubmitRef.current
    const held = model ? heldSendsRef.current.splice(0) : []
    for (const text of held.splice(0, pending?.behind ?? 0)) {
      onSubmit({ text, attachments: [] })
    }
    // Without a model the person's own goes too: the chat says what is
    // missing, as for any Enter then. Not the one that waits for the model.
    if (
      pending !== null &&
      (model || (pending.own && pending !== waitsForModel))
    ) {
      setPending(null)
      handleSubmit()
    }
    for (const text of held) {
      onSubmit({ text, attachments: [] })
    }
  }, [
    submitDisabled,
    model,
    waitsForModel,
    onSubmit,
    handleSubmit,
    heldSendsRef,
    setPending,
  ])

  // The drop zone is the whole chat pane, claimed in the capture phase — see
  // `use-file-drop`. A drop onto the transcript, where people actually let go
  // of a screenshot, lands here too, and the editor never gets to eat it.
  const shell = useRef<HTMLDivElement>(null)
  // The typeahead menus take the card's width and hang above it.
  const card = useRef<HTMLDivElement>(null)
  const dragging = useFileDrop({
    anchorRef: shell,
    disabled: Boolean(inputDisabled),
    onFiles: (files, folders) => void attachFiles(files, folders),
    ...mentionDroppedChat({
      sessionId,
      chatTitle,
      mention: (provider, id) => {
        const editor = lexicalEditorRef.current
        editor?.update(() => $insertWorkerMention(provider, id))
        editor?.focus()
      },
    }),
  })

  const attachmentsContext = useMemo(
    () => ({ byId: new Map(attachments.map((a) => [a.id, a])) }),
    [attachments],
  )

  useModelChords(
    shell,
    {
      selected: model,
      options: modelOptions,
      thinkingLevel,
      onThinkingLevelChange,
      speed,
      onSpeedChange,
      modelOptions: modelOptionChoices,
      onModelOptionsChange,
    },
    {
      enabled: !(
        optionsDisabled ||
        modelLocked ||
        modelSwitching ||
        lockedModel ||
        modelLockedReason
      ),
      effort: harnessControls.model && harnessControls.effort,
    },
  )
  const permissionModeDecides =
    showPermissionMode && !(agentOptions && requestsRule(agentOptions.view))

  const reduceMotion = useReducedMotion()
  const renderActionButton = () =>
    isStreaming &&
    !(
      queueWhileStreaming &&
      (hasText || attachments.length > 0 || browseId !== null)
    ) ? (
      <Tooltip>
        <TooltipTrigger
          render={
            <MotionPressable
              initial="rest"
              animate="rest"
              whileHover={reduceMotion ? undefined : 'hover'}
              whileTap={reduceMotion ? undefined : 'pressed'}
              variants={actionPressVariants}
              transition={actionPressSpring}
              onClick={onStop}
              disabled={stopping}
              aria-label={stopping ? 'stopping' : 'stop generating'}
              className={cn(actionButtonClass, actionReadyClass)}
            >
              {stopping ? (
                <Loader2 aria-hidden className="size-4 shrink-0 animate-spin" />
              ) : (
                <Square aria-hidden className="size-4 shrink-0 fill-current" />
              )}
            </MotionPressable>
          }
        />
        <TooltipContent side="top">
          {stopping ? 'Stopping' : 'Stop generating'}
        </TooltipContent>
      </Tooltip>
    ) : (
      <Tooltip>
        <TooltipTrigger
          render={
            <MotionPressable
              initial="rest"
              animate="rest"
              whileHover={reduceMotion ? undefined : 'hover'}
              whileTap={reduceMotion ? undefined : 'pressed'}
              variants={actionPressVariants}
              transition={actionPressSpring}
              onClick={handleSubmit}
              disabled={inputDisabled || (submitBlocked && !holdSubmit)}
              aria-busy={waits || undefined}
              aria-label={
                waits
                  ? 'waiting to send'
                  : isStreaming
                    ? 'queue message'
                    : 'send message'
              }
              className={cn(
                actionButtonClass,
                hasText || attachments.length > 0
                  ? actionReadyClass
                  : actionIdleClass,
              )}
            >
              {waits ? (
                <Loader2 aria-hidden className="size-4 shrink-0 animate-spin" />
              ) : (
                <SendGlyph />
              )}
            </MotionPressable>
          }
        />
        <TooltipContent side="top">
          {waits
            ? WAITS_TO_SEND
            : `${isStreaming ? 'Queue message' : 'Send message'} · ${sendShortcutLabel(sendKey)}`}
        </TooltipContent>
      </Tooltip>
    )

  const renderModelPicker = (layout: 'narrow' | 'wide') => (
    <ComposerModelPicker
      layout={layout}
      capabilities={harnessControls}
      disabled={optionsDisabled && !modelPaused}
      pausedReason={modelPaused}
      selected={model}
      options={modelOptions}
      harness={harness}
      harnesses={harnessChoice}
      lockedReason={modelLockedReason}
      switching={modelSwitching}
      loading={catalogLoading}
      providers={modelProviders}
      openRequest={modelPickerOpenRequest}
      openQuery={modelPickerOpenQuery}
      locked={!!modelLocked}
      fixed={lockedModel}
      onSelect={onModelChange}
      thinkingLevel={thinkingLevel}
      onThinkingLevelChange={onThinkingLevelChange}
      speed={speed}
      onSpeedChange={onSpeedChange}
      modelOptions={modelOptionChoices}
      onModelOptionsChange={onModelOptionsChange}
      optionsError={modelOptionsError}
    />
  )

  const editor = (
    <ComposerAttachmentsContext.Provider value={attachmentsContext}>
      <LexicalShell
        lexicalEditorRef={lexicalEditorRef}
        ariaLabel={inputLabel}
        onChange={(text) => {
          textRef.current = text
          setHasText(text.trim().length > 0)
          if (browseIdRef.current === null) onTextChange?.(text)
          if (pendingSubmitRef.current?.text !== text) setPending(null)
        }}
        onSubmit={handleSubmit}
        clearToken={clearToken}
        placeholder={
          blocked
            ? blockedPlaceholder
            : isStreaming
              ? queueWhileStreaming
                ? 'Queue a message…'
                : 'Generating a response…'
              : idlePlaceholder
        }
        disabled={inputDisabled}
        autoFocus={autoFocus}
        slashCompact={harnessControls.compact}
        slashHarness={harness}
        externalInput={externalInput}
        composerId={composerId}
        initialContent={resolvedInitialContent}
        functionEntries={functionEntries}
        searchFiles={searchFiles}
        mentionContext={mentionContext}
        onOpenFileMention={onOpenFileMention}
        menuFrameRef={card}
        onHistoryNav={onEditQueued ? handleHistoryNav : undefined}
      />
    </ComposerAttachmentsContext.Provider>
  )
  // Anything but iii asking first is said in words, and on the folded line.
  const permissionsStandOut =
    Boolean(permissionNote) ||
    (permissionModeDecides &&
      !permissionModeLoading &&
      permissionMode !== 'manual')
  const hasContent = hasText || attachments.length > 0
  // A side chat's one row on a phone keeps the place for Send; "+" dictates.
  const oneRow = mobileLayout && compact === true
  // Emptied, a message of the queue is removed with Send.
  const writes = hasContent || browseId !== null
  const sends = writes || oneRow
  const { folded } = usePhoneFold(shell, {
    enabled: mobileLayout && !compact && !showSuggestions,
    held: writes || attachNotice !== null,
  })
  const oneLine = oneRow || folded
  useRowFocus(shell)
  useLayoutEffect(() => {
    oneLineRef.current = oneLine
  }, [oneLine])
  const quiet = useQuietControls(sessionId ?? '')
  const bar = useMessageBar()
  // Taken out of the box they are behind "+", and here only while they say
  // something: anything but iii asking first is never out of sight.
  const permissionsInBar =
    isInBar(bar, OWN_BUTTON.permissions) || permissionsStandOut
  const modeInBar =
    isInBar(bar, OWN_BUTTON.mode) ||
    (agentOptions ? agentModeStandsOut(agentOptions.view) : false)
  const [agentName, setAgentName] = useState<string | null>(null)
  const [agentPage, setAgentPage] = useState<HTMLElement | null>(null)
  const agentNode = agentPicker?.({
    inBar: isInBar(bar, OWN_BUTTON.agent),
    page: agentPage,
    onName: setAgentName,
    onDone: () => setSettingsOpen(false),
  })
  // In both phone layouts: a message can be sent from either.
  const permissionButton =
    permissionNote || permissionModeDecides ? (
      <PermissionButton
        note={permissionNote}
        mode={permissionModeLoading ? null : permissionMode}
        // A note is explained in the sheet; a mode is picked on its page.
        onOpen={() => openSettings(permissionNote ? 'settings' : 'permissions')}
      />
    ) : null
  const permissionPicker = permissionNote ? (
    <span
      className="composer-fold flex shrink-0 items-center"
      data-fold="permission-note"
    >
      <PermissionNotePill note={permissionNote} />
    </span>
  ) : permissionModeDecides ? (
    <span
      className="composer-fold flex shrink-0 items-center"
      data-fold="permissions"
      data-quiet={permissionsStandOut ? undefined : ''}
    >
      <PermissionModePicker
        value={permissionMode}
        onChange={onPermissionModeChange}
        disabled={optionsDisabled}
        loading={permissionModeLoading}
      />
    </span>
  ) : null
  const attachInputRef = useRef<HTMLInputElement>(null)

  /* The strip on top of the card, at every width: the folder and the branch. A phone gets the same layout as the desktop, so its toolbar
     row keeps room for the agent and the model. */
  const showTray = workingDirShown && folderRow
  // Gone from sight it stays mounted: a worker's control that is making a
  // worktree when the first message goes still moves the chat, or says why not.
  const hadTray = useRef(false)
  if (showTray) hadTray.current = true
  const folderPicker: FolderPickerProps = {
    value: workingDir ?? null,
    onChange: (dir) => onWorkingDirChange?.(dir),
    externalError: workingDirError,
    defaultDir: defaultWorkingDir,
    worktrees: worktreePicker,
    noProject: workingDirNoProject,
  }
  const trayRef = useRef<HTMLDivElement>(null)
  const handledFolderRequest = useRef(folderRequest)
  // The row's picker takes a request for the folder itself.
  useEffect(() => {
    if (!folderRequest || handledFolderRequest.current === folderRequest) return
    handledFolderRequest.current = folderRequest
    if (showTray && folderRequest.part === 'branch') {
      // After the palette has given the focus back.
      requestAnimationFrame(() => focusProjectControl(trayRef.current))
    }
  }, [folderRequest, showTray])

  // A desktop's "+" lists at least the files and the commands.
  const listsMore =
    !inputDisabled ||
    Boolean(showMemoryBank && onMemoryBankChange) ||
    quiet.list.length > 0 ||
    agentName !== null
  // Gone while it was open, or asked for while it was gone, the menu doesn't
  // come back open.
  useEffect(() => {
    if (settingsOpen && !mobileLayout && !listsMore) setSettingsOpen(false)
  }, [settingsOpen, mobileLayout, listsMore])
  const settings = (
    <ChatSettingsSheet
      presentation={mobileLayout ? 'sheet' : 'menu'}
      open={settingsOpen}
      openAt={settingsPage}
      // Its own button opens the list, wherever the palette led to before.
      onOpenChange={(open) =>
        open ? openSettings('settings') : setSettingsOpen(false)
      }
      model={model}
      modelOptions={modelOptions}
      harness={harness}
      harnessChoice={harnessChoice}
      modelLockedReason={modelLockedReason ?? modelPaused}
      modelSwitching={modelSwitching}
      modelProviders={modelProviders}
      showReasoningEffort={harnessControls.effort}
      catalogLoading={catalogLoading}
      permissionMode={permissionMode}
      permissionModeLoading={permissionModeLoading}
      // A desktop has a button for these in the row, unless it was taken out.
      showPermissionMode={
        permissionModeDecides && (mobileLayout || !permissionsInBar)
      }
      permissionNote={mobileLayout ? permissionNote : null}
      thinkingLevel={thinkingLevel}
      speed={speed}
      onSpeedChange={onSpeedChange}
      modelOptionChoices={modelOptionChoices}
      onModelOptionsChange={onModelOptionsChange}
      modelOptionsError={modelOptionsError}
      showMemoryBank={showMemoryBank}
      memoryBank={memoryBank}
      disabled={optionsDisabled}
      offReason={
        // The agent alone is never off.
        !(mobileLayout || showMemoryBank)
          ? undefined
          : isStreaming
            ? "What's off can't be changed while the agent works."
            : blocked
              ? "What's off can't be changed until the harness runs."
              : undefined
      }
      showModel={
        mobileLayout && (harnessControls.model || Boolean(harnessChoice))
      }
      modelDisabled={
        modelLocked ||
        lockedModel !== undefined ||
        (!harnessControls.model && !harnessChoice)
      }
      onModelChange={onModelChange}
      onMemoryBankChange={onMemoryBankChange}
      onThinkingLevelChange={onThinkingLevelChange}
      onPermissionModeChange={onPermissionModeChange}
      attachDisabled={inputDisabled}
      // On a desktop these stay in the toolbar: they hold state, so once.
      controls={mobileLayout ? composerControls : undefined}
      // Where Send has the microphone's place, or there is none.
      onDictate={
        onDictate && (sends || onDictate.installs) && !inputDisabled
          ? () => {
              const field = lexicalEditorRef.current
              if (field) field.focus(() => onDictate.run())
            }
          : undefined
      }
      dictateInstalls={onDictate?.installs}
      onCommands={
        inputDisabled
          ? undefined
          : () => {
              const field = lexicalEditorRef.current
              // Focus first: the menu follows the caret.
              field?.focus(() =>
                field.update(() => {
                  const selected = $getSelection()
                  // Behind what is selected, a chip too, not in its place.
                  const chip = $isNodeSelection(selected)
                    ? selected.getNodes().at(-1)
                    : undefined
                  const after = (chip?.getIndexWithinParent() ?? 0) + 1
                  const selection = chip
                    ? chip.getParent()?.select(after, after)
                    : selected
                  if (!$isRangeSelection(selection)) return
                  const { key, offset, type } = selection.isBackward()
                    ? selection.anchor
                    : selection.focus
                  selection.anchor.set(key, offset, type)
                  selection.focus.set(key, offset, type)
                  const node = selection.anchor.getNode()
                  const before = $isElementNode(node)
                    ? node.getChildAtIndex(offset - 1)
                    : node
                  const text = before?.getTextContent() ?? ''
                  const joins = $isElementNode(node)
                    ? before !== null && !/\s$/.test(text)
                    : /\S$/.test(text.slice(0, offset))
                  selection.insertText(joins ? ' /' : '/')
                }),
              )
            }
      }
      quietControls={quiet.list}
      onQuietControl={(id) => {
        quiet.keep(id)
        // After the menu has given the focus back.
        requestAnimationFrame(() => openQuietControl(shell.current, id))
      }}
      agent={
        agentPicker && agentName !== null
          ? { name: agentName, pageRef: setAgentPage }
          : undefined
      }
      agentOptions={mobileLayout || !modeInBar ? agentOptions : null}
      editsBar={externalInput}
      running={!!isStreaming}
      agentOptionsDisabled={blocked}
      onAttachFiles={
        harnessControls.attachments
          ? () => {
              // Inside the tap, so the browser lets the picker open.
              attachInputRef.current?.click()
              setSettingsOpen(false)
            }
          : undefined
      }
    />
  )

  return (
    <div
      ref={shell}
      // The chat the person typed in last is where outside text goes when
      // several are open.
      onFocusCapture={() => markComposerUsed(composerId)}
      data-composer-streaming={isStreaming ? 'true' : undefined}
      data-composer-compact={oneLine ? 'true' : undefined}
      data-composer-folded={folded || undefined}
      // learn-iii-composer: tour anchor (workers/learn-iii). Do not remove.
      className="learn-iii-composer composer-shell relative"
      data-composer-welcome={showSuggestions || undefined}
    >
      {/* The tray above the card: where the message runs — the folder and
 a worker's project controls (the branch). */}
      {showTray || (hadTray.current && workingDirShown) ? (
        <div
          ref={trayRef}
          className={
            showTray
              ? 'composer-tray flex min-w-0 items-center gap-2 font-inter text-sm text-ink-faint'
              : 'hidden'
          }
        >
          <div className="flex min-w-0 flex-1 items-center gap-0.5">
            {
              <>
                <DirectoryPicker
                  {...folderPicker}
                  color={projectColor}
                  locked={workingDirLocked}
                  // Out of sight it takes no request, now or once it is back.
                  disabled={optionsDisabled || workingDirPending || !showTray}
                  hidden={!showTray}
                  openRequest={
                    folderRequest?.part === 'folder'
                      ? folderRequest.seq
                      : undefined
                  }
                  triggerAppearance="chip"
                  popoverAlign="start"
                  className="min-w-0 max-w-[55%] shrink-0 [&>button]:h-7 [&>button]:rounded-md [&>button]:px-2 [&>button]:text-sm [&>button]:text-ink-faint [&>button:hover]:bg-surface-hover [&>button:hover]:text-ink"
                />
                <div data-project-controls="" className="contents">
                  {projectControls}
                </div>
                {showTray && workingDirError ? (
                  <span
                    role="status"
                    title={workingDirError}
                    className="min-w-0 truncate text-warn"
                  >
                    {workingDirError}
                  </span>
                ) : null}
              </>
            }
          </div>
        </div>
      ) : null}
      <div
        ref={card}
        className={cn(
          'composer-card relative',
          composerCardClass,
          dragging && 'ring-3 ring-ring/50',
        )}
      >
        <div>
          {dragging ? (
            <div className="flex items-center justify-center border-b border-border px-3 py-2 font-mono text-xs text-ink-faint">
              {dragging === 'chat'
                ? 'drop to mention this chat'
                : `drop to attach · up to ${formatMegabytes(MAX_ATTACHMENT_BYTES)} each`}
            </div>
          ) : attachNotice ? (
            <div
              role="alert"
              data-attach-notice=""
              className="flex items-start gap-2 border-b border-border py-1.5 pr-1.5 pl-3 font-inter text-sm text-ink"
            >
              <TriangleAlert
                aria-hidden
                className="mt-1 size-4 shrink-0 text-warn"
              />
              <p className="min-w-0 flex-1 py-0.5 text-pretty">
                {attachNotice}
              </p>
              <IconButton
                label="Dismiss notice"
                tooltip={false}
                size="sm"
                onClick={() => setAttachNotice(null)}
              >
                <X aria-hidden />
              </IconButton>
            </div>
          ) : null}

          {header}

          {/* The attachments are chips in the draft itself (see
              `lexical/AttachmentNode`): there is no strip above it. */}

          {/* One line on a phone while nobody writes, else the text with its
              row below. The same elements in the same places: a field or a
              microphone that is built anew loses its text or its recording. */}
          <div className={oneLine ? 'composer-one-line' : undefined}>
            <div
              className={cn('composer-editor-slot', !oneLine && 'px-1 pt-1')}
            >
              {editor}
            </div>
            {/* Tapping a toolbar button must not take the caret: that drops the
                keyboard, and the tap would land on a surface that just moved.
                On the mouse event a browser makes of a tap: cancelled there, the
                focus stays and the click still comes. */}
            {/* Never wrapping: "+", the model by its name, the permissions, and
                at the end, where the thumb lands, the microphone or Send. */}
            {/* biome-ignore lint/a11y/noStaticElementInteractions: only keeps the caret in the text; its buttons are the controls */}
            <div
              className="composer-mobile-toolbar flex min-w-0 flex-nowrap items-center gap-1 px-2 pb-2 sm:hidden"
              onMouseDown={(event) => {
                // Not for what a popup of these buttons sends up here: its
                // search could never be tapped.
                if (event.currentTarget.contains(event.target as Node))
                  event.preventDefault()
              }}
            >
              {/* The desktop's outlined +, as big as send beside it. */}
              <Button
                variant="secondary"
                size={oneLine ? 'icon-touch' : 'icon-lg'}
                onClick={() => openSettings('settings')}
                aria-label="attach files, model and settings"
                className="relative"
              >
                <Plus className="size-4 shrink-0" aria-hidden />
              </Button>
              <span className={oneLine ? 'hidden' : 'contents'}>
                <ComposerActionsSlot layout="narrow">
                  {agentNode}
                </ComposerActionsSlot>
              </span>
              {oneLine ? null : renderModelPicker('narrow')}
              {!permissionsInBar || (folded && !permissionsStandOut)
                ? null
                : permissionButton}
              {oneLine ? null : <span aria-hidden className="min-w-0 flex-1" />}
              <MicOrSend
                sends={sends}
                stops={!!isStreaming}
                actions={
                  <ComposerActionsSlot layout="narrow">
                    {composerActions}
                  </ComposerActionsSlot>
                }
              >
                {renderActionButton()}
              </MicOrSend>
            </div>
          </div>
          {harnessControls.attachments ? (
            <input
              ref={attachInputRef}
              type="file"
              multiple
              hidden
              onChange={async (event) => {
                const files = Array.from(event.target.files ?? [])
                event.target.value = ''
                if (files.length > 0) {
                  handleAttach(await attachmentsFromFiles(files))
                }
              }}
            />
          ) : null}

          {/* Desktop toolbar: on the left "+" and what this chat has changed,
              by name, each folding to its icon as the row narrows
              (`.composer-fold`); on the right what answers, what it may do, and
              the microphone or Send. */}
          {/* biome-ignore lint/a11y/noStaticElementInteractions: a shortcut; "+" leads there too */}
          <div
            className="composer-desktop-toolbar hidden min-w-0 items-center gap-1 px-2 pb-2 sm:flex"
            // Which buttons stand here. Not on what one of them opened, which
            // React hands up here too.
            onContextMenu={(event) => {
              if (mobileLayout || !externalInput) return
              if (!event.currentTarget.contains(event.target as Node)) return
              event.preventDefault()
              openSettings('bar')
            }}
          >
            {/* No `min-w-0`: this group keeps the width of its controls, so
                a narrow row squeezes the model's name and never draws the
                right-hand group over them. */}
            <div className="flex flex-1 items-center gap-1">
              {mobileLayout ? null : listsMore ? (
                settings
              ) : harnessControls.attachments ? (
                <AttachmentButton
                  onAttach={handleAttach}
                  disabled={inputDisabled}
                />
              ) : null}
              {composerControls && !mobileLayout ? (
                <span
                  className="composer-fold flex min-w-0 shrink-0 items-center gap-1"
                  data-fold="controls"
                >
                  <QuietControlsContext.Provider value={quiet}>
                    {composerControls}
                  </QuietControlsContext.Provider>
                </span>
              ) : null}
              {agentPicker ? (
                <span
                  className="composer-fold flex shrink-0 items-center"
                  data-fold="agent"
                >
                  <ComposerActionsSlot layout="wide">
                    {agentNode}
                  </ComposerActionsSlot>
                </span>
              ) : null}
              {showMemoryBank &&
              onMemoryBankChange &&
              (memoryBank || isInBar(bar, OWN_BUTTON.memory)) ? (
                <span
                  className="composer-fold flex shrink-0 items-center"
                  data-fold="memory"
                >
                  <BankPicker
                    value={memoryBank ?? null}
                    onChange={(next) => {
                      onMemoryBankChange(next)
                      // This button goes with its bank: on to "+", which lists
                      // the memory too.
                      if (next === null && !isInBar(bar, OWN_BUTTON.memory))
                        requestAnimationFrame(() =>
                          shell.current
                            ?.querySelector<HTMLElement>(
                              '[data-chat-options-trigger]',
                            )
                            ?.focus(),
                        )
                    }}
                    disabled={optionsDisabled}
                  />
                </span>
              ) : null}
              {agentOptions && modeInBar ? (
                <span
                  className="composer-fold flex shrink-0 items-center"
                  data-fold="agent-options"
                >
                  {/* A change made mid-turn waits for the next message, so
                      unlike the turn options it stays open while one runs. */}
                  <AgentOptionsMenu
                    options={agentOptions}
                    running={!!isStreaming}
                    permissionMode={
                      showPermissionMode && !permissionModeLoading
                        ? permissionMode
                        : null
                    }
                    disabled={blocked}
                  />
                </span>
              ) : null}
            </div>
            <div className="flex min-w-0 items-center justify-end gap-1">
              {renderModelPicker('wide')}
              {permissionsInBar ? permissionPicker : null}
              {/* Mid-stream the end shows Stop, but the moment the composer
                  holds queueable content (text or attachments) it flips to
                  send: the editor advertises "queue a message…", and the click
                  must queue it, not kill the turn. */}
              <MicOrSend
                sends={sends}
                stops={!!isStreaming}
                actions={
                  <ComposerActionsSlot layout="wide">
                    {composerActions}
                  </ComposerActionsSlot>
                }
              >
                {renderActionButton()}
              </MicOrSend>
            </div>
          </div>
        </div>
      </div>
      {/* The prompts stay mounted while a draft exists — faded and inert —
 because the welcome stack is centred: unmounting them on the first
 keystroke would shrink the stack and drop the composer mid-type. */}
      {showSuggestions && !inputDisabled && !isStreaming ? (
        <StarterPrompts
          dormant={hasText || attachments.length > 0}
          onPick={(prompt) => {
            if (textRef.current.trim()) return
            const target = lexicalEditorRef.current
            // Commit the content before focus adds a history-merge tag,
            // which the editor's draft-change listener deliberately skips.
            target?.update(
              () => {
                $fillComposerMarkdown(prompt)
                $getRoot().getLastChild()?.selectEnd()
              },
              { discrete: true },
            )
            target?.focus()
          }}
        />
      ) : null}

      {mobileLayout ? settings : null}
    </div>
  )
}
