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
  SKIP_DOM_SELECTION_TAG,
} from 'lexical'
import { motion, useReducedMotion } from 'motion/react'
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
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
import { LockedModelLabel } from '@/components/ui/LockedModelLabel'
import { Pressable } from '@/components/ui/Pressable'
import { uid } from '@/hooks/use-conversations'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import type { WorktreeChoice } from '@/hooks/use-worktree-choice'
import {
  type DraftAttachmentChange,
  mergeSyncedAttachments,
} from '@/lib/attachments/draft-attachments'
import {
  attachmentsFromFiles,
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
  claimHeldFiles,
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
import {
  bindingMatchesEvent,
  formatBinding,
  shortcutPlatform,
} from '@/lib/keybindings/bindings'
import type { MentionSearchContext } from '@/lib/mentions/types'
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
import type {
  ComposerControlProps,
  ComposerControlRegistration,
} from '@/types/injectable-ui'
import { AttachmentButton } from './AttachmentButton'
import { GENERIC_COMPOSER_PLACEHOLDER } from './agent-defaults'
import { AgentOptionsMenu } from './agent-options/AgentOptionsMenu'
import type { AgentOptionsHandle } from './agent-options/use-agent-options'
import { BankPicker } from './BankPicker'
import { SendGlyph } from './ChatGlyphs'
import { ChatSettingsSheet } from './ChatSettingsSheet'
import { ComposerPlace } from './composer/ComposerPlace'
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
import { effortOptionsFor, ModelPicker } from './ModelPicker'
import { CYCLE_EFFORT_BINDING } from './PinnedModelMenu'
import {
  type HistoryTarget,
  nextHistoryTarget,
  queuedTargetFor,
} from './queue-history'
import { TOGGLE_FAST_BINDING, toggledSpeed } from './SpeedControl'
import { useFileDrop } from './use-file-drop'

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

/**
 * Injected composer controls (`host.chat.registerComposerControl`) rendered
 * for one session and split by where they sit: `project` ones go to the
 * working-directory strip, `agent` ones beside the agent picker (in the
 * Options list when the chat has none), the rest (and a placement this
 * console does not know) beside the model picker.
 */
export function composerControlNodes(
  controls: readonly ComposerControlRegistration[],
  props: ComposerControlProps,
  hasAgentPicker = true,
): { footer: ReactNode[]; project: ReactNode[]; agent: ReactNode[] } {
  const nodes = {
    footer: [] as ReactNode[],
    project: [] as ReactNode[],
    agent: [] as ReactNode[],
  }
  for (const { id, placement, label, render: Control } of controls) {
    if (placement === 'project') {
      nodes.project.push(<Control key={id} {...props} />)
    } else if (placement === 'agent' && hasAgentPicker) {
      nodes.agent.push(<Control key={id} {...props} />)
    } else {
      nodes.footer.push(
        <ComposerPickerRow key={id} label={label}>
          <Control {...props} />
        </ComposerPickerRow>,
      )
    }
  }
  return nodes
}

/**
 * Where the pickers after the model are rendered: on their own (the phone
 * sheet) they are bare pills; in the Options popover's list each sits
 * beside its name.
 */
export const ComposerPickerListContext = createContext(false)

function ComposerPickerRow({
  label,
  children,
}: {
  label?: string
  children: ReactNode
}) {
  const listed = useContext(ComposerPickerListContext)
  if (!listed) return <>{children}</>
  if (!label) {
    // A control that renders null leaves its display:contents wrapper empty: no row.
    return (
      <span className="col-span-2 flex min-h-9 min-w-0 items-center has-[>[data-iii-ui]:empty]:hidden">
        {children}
      </span>
    )
  }
  return (
    <>
      <span className="text-sm text-ink-faint">{label}</span>
      <span className="flex min-h-9 min-w-0 items-center">{children}</span>
    </>
  )
}

export interface ComposerSubmitPayload {
  text: string
  attachments: Attachment[]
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

/** Why a held send did not go out: what it waited for failed, the chat came
 *  into a block that does not end by itself, or another composer took this
 *  one's place first. */
export type HeldDropReason = 'failed' | 'blocked' | 'replaced'

interface PendingSubmit {
  text: string
  /** The person's Enter; false for an insert that asked to be sent. */
  own: boolean
  /** How many texts of pages waited already: they go first. */
  behind?: number
}

const WAITS_TO_SEND = 'Goes out as soon as the chat can send'

/** The project row chevron folds the editor away on phones. */
interface ComposerProps {
  model: ModelId | null
  modelOptions: ModelOption[]
  catalogLoading?: boolean
  /** Increment to open the visible model picker from an external CTA. */
  modelPickerOpenRequest?: number
  /** Agent profile owns model + effort for this session. */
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
  /** The person sent this themselves, with Enter or the button; told before
   *  `onSubmit`, which gets every message. */
  onSentByHand?: (sent: {
    text: string
    /** They wrote in the box: the page did not put all of it there. */
    typed: boolean
    withFiles: boolean
  }) => void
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
  agentPicker?: ReactNode
  /**
   * The Harness chip (chat harnesses M2), first in the bar: who runs this
   * conversation. Absent on an engine without the harness catalogue.
   */
  harnessPicker?: ReactNode
  /**
   * The controls the conversation's harness takes (D10): without `model`
   * there is no model picker, without `effort` no effort slider, without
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
  /** What stands under the box instead of the starter prompts. */
  renderSuggestions?: (box: {
    /** Something is typed or attached. */
    dormant: boolean
    fill: (prompt: string) => void
  }) => ReactNode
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
   * its controls are in the Context pane then.
   */
  folderRow?: boolean
  /** Whether a new chat gets a worktree of its own; without it no choice. */
  worktreeChoice?: WorktreeChoice
  /** An ask from the palette to change the folder or the branch here. */
  folderRequest?: FolderRequest
  /** A new chat's row has the folder: its headline has none (no project yet). */
  folderInRow?: boolean
  /** Open the picker in a new chat's headline, where its folder stands. */
  openInHeadline?: () => void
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
  modelLocked,
  lockedModel,
  permissionMode,
  permissionModeLoading,
  showPermissionMode = true,
  permissionNote,
  thinkingLevel,
  speed,
  onSpeedChange,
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
  onSentByHand,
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
  agentPicker,
  harnessPicker,
  harnessControls = ALL_HARNESS_CAPABILITIES,
  harness,
  modelProviders,
  showSuggestions = false,
  renderSuggestions,
  composerControls,
  projectControls,
  projectColor,
  folderRow = true,
  worktreeChoice,
  folderRequest,
  folderInRow = false,
  openInHeadline,
  functionEntries,
  searchFiles,
  mentionContext,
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
  const [mobileSettingsOpen, setMobileSettingsOpen] = useState(false)
  const [settingsPage, setSettingsPage] = useState<'settings' | 'permissions'>(
    'settings',
  )
  const openMobileSettings = (page: 'settings' | 'permissions') => {
    setSettingsPage(page)
    setMobileSettingsOpen(true)
  }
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

  const inputDisabled = blocked || (isStreaming && !queueWhileStreaming)
  const submitDisabled = inputDisabled || submitBlocked
  // Turn options are frozen on the running turn; changing them mid-stream
  // would silently not apply, so the pickers stay locked while streaming.
  const optionsDisabled = isStreaming || blocked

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
    if (submitDisabled) {
      // A block that ends by itself, like a chat still loading: the send is
      // held and goes the moment it can (the pending-send effect below), its
      // text left in the editor until then.
      if (
        holdSubmit &&
        (browseId !== null || textRef.current.trim() || attachments.length > 0)
      ) {
        // Not `textRef`: a restored draft can be spelled otherwise.
        setPending({
          text:
            lexicalEditorRef.current?.read(() => $exportComposerMarkdown()) ??
            textRef.current,
          own: true,
          behind: heldSendsRef.current.length,
        })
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

  // Whether the person wrote in this box, or the page alone put words there.
  const typedRef = useRef(false)
  useEffect(() => {
    const box = shell.current
    if (!box) return
    const typed = (event: Event) => {
      const kind = event instanceof InputEvent ? event.inputType : 'paste'
      if (/^(paste|insert(?!Paragraph|LineBreak))/.test(kind))
        typedRef.current = true
    }
    box.addEventListener('beforeinput', typed, true)
    box.addEventListener('paste', typed, true)
    return () => {
      box.removeEventListener('beforeinput', typed, true)
      box.removeEventListener('paste', typed, true)
    }
  }, [])

  /** Enter and the button: the person's own hand, unlike the sends below. */
  const submitByHand = useCallback(() => {
    const text = textRef.current.trim()
    // One that waits goes out by itself, so it counts now.
    if (text && browseId === null && (!submitDisabled || holdSubmit)) {
      onSentByHand?.({
        text,
        typed: typedRef.current,
        withFiles: attachments.length > 0,
      })
      typedRef.current = false
    }
    handleSubmit()
  }, [
    browseId,
    submitDisabled,
    holdSubmit,
    onSentByHand,
    handleSubmit,
    attachments.length,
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
  const handleAttach = useCallback(
    (picked: Attachment[], placement: AttachmentPlacement = 'caret') => {
      if (picked.length === 0) return
      const { fit, notice } = splitOversized(picked)
      setAttachNotice(notice)
      if (fit.length === 0) return
      const next = withOwnNames(fit, attachmentsRef.current)
      updateAttachments([...attachmentsRef.current, ...next], {
        reason: 'attach',
      })
      // The chips go into the draft where the caret is (the toolbar's
      // pointerdown is cancelled, so it is still there), or at its end.
      // A file that arrives under a window over the chat leaves the caret there.
      const inWindow =
        document.activeElement?.closest('[role="dialog"]') != null
      lexicalEditorRef.current?.update(
        () => {
          $insertAttachmentNodes(next, placement)
        },
        inWindow ? { tag: SKIP_DOM_SELECTION_TAG } : undefined,
      )
    },
    [updateAttachments],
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
            restored.push(chip)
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
    async (files: File[]) => {
      if (files.length === 0) return
      handleAttach(await attachmentsFromFiles(files))
    },
    [handleAttach],
  )
  const generatedComposerId = useId()
  const composerId = composerIdProp ?? generatedComposerId
  const shell = useRef<HTMLDivElement>(null)
  // Mounted, but in a tab behind another: `inert` keeps it out of reach.
  const isHidden = useCallback(
    () => Boolean(shell.current?.closest('[inert]')),
    [],
  )
  // One of the chats outside text can be handed to while it is mounted.
  useEffect(
    () =>
      externalInput
        ? registerComposer(composerId, sessionId, isHidden)
        : undefined,
    [composerId, externalInput, sessionId, isHidden],
  )
  useEffect(
    () =>
      externalInput
        ? onComposerAttach((files) => void attachFiles(files), composerId)
        : undefined,
    [attachFiles, externalInput, composerId],
  )
  // Files dropped on the chat's row in the list, before the chat was open. Not
  // for one nobody sees: the chat is opening somewhere else for them.
  useEffect(() => {
    if (externalInput && sessionId && !isHidden())
      void attachFiles(claimHeldFiles(sessionId))
  }, [attachFiles, externalInput, sessionId, isHidden])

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
      if (!editor || drafting || insertsWaitRef.current) {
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
    // missing, as for any Enter then.
    if (pending !== null && (model || pending.own)) {
      setPending(null)
      handleSubmit()
    }
    for (const text of held) {
      onSubmit({ text, attachments: [] })
    }
  }, [submitDisabled, model, onSubmit, handleSubmit, heldSendsRef, setPending])

  // The drop zone is the whole chat pane, claimed in the capture phase — see
  // `use-file-drop`. A drop onto the transcript, where people actually let go
  // of a screenshot, lands here too, and the editor never gets to eat it.
  // The typeahead menus take the card's width and hang above it.
  const card = useRef<HTMLDivElement>(null)
  const dragging = useFileDrop({
    anchorRef: shell,
    disabled: Boolean(inputDisabled),
    onFiles: (files) => void attachFiles(files),
  })

  const attachmentsContext = useMemo(
    () => ({ byId: new Map(attachments.map((a) => [a.id, a])) }),
    [attachments],
  )

  // ⌘⇧/ steps the effort to the next level the model offers, wrapping; the
  // menu's footer names the chord and does the same on click.
  const selectedOption = modelOptions.find((option) => option.id === model)
  const takesEffort = harnessControls.model && harnessControls.effort
  const permissionModeDecides =
    showPermissionMode && !(agentOptions && requestsRule(agentOptions.view))
  const cycleEffort = useCallback(() => {
    if (!takesEffort || optionsDisabled || modelLocked || lockedModel) return
    const levels = effortOptionsFor(selectedOption).filter(
      (option) => !option.disabled,
    )
    if (levels.length < 2) return
    const at = levels.findIndex((option) => option.effort === thinkingLevel)
    const next = levels[(at + 1) % levels.length]
    if (next) onThinkingLevelChange(next.effort)
  }, [
    takesEffort,
    optionsDisabled,
    modelLocked,
    lockedModel,
    selectedOption,
    thinkingLevel,
    onThinkingLevelChange,
  ])

  // Listened for on the shell, so the chord works from the editor and from
  // any picker inside the card alike.
  const cycleEffortRef = useRef(cycleEffort)
  cycleEffortRef.current = cycleEffort
  // ⌘⇧E flips Fast on a model that offers it (the Fast row names the chord).
  // True when it did: only then does the chord claim the key.
  const toggleFast = (): boolean => {
    if (optionsDisabled || modelLocked || lockedModel || !onSpeedChange)
      return false
    const next = toggledSpeed(selectedOption, speed)
    if (!next) return false
    onSpeedChange(next)
    return true
  }
  const toggleFastRef = useRef(toggleFast)
  toggleFastRef.current = toggleFast
  // Both chords reach the whole chat pane, not just the editor: pressed with
  // the transcript focused (a click in the message area focuses the pane) they
  // still apply. In a split each pane answers only for itself; a composer
  // outside a workspace pane (an aside) keeps to its own card. The model menu
  // renders outside the pane and answers ⌘⇧E itself (ModelPicker).
  useEffect(() => {
    const node = shell.current
    if (!node) return
    const scope =
      node.closest<HTMLElement>(
        '[data-pane-tab-id], [data-workspace-pane-id]',
      ) ?? node
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.target instanceof Node) || !scope.contains(event.target))
        return
      if (bindingMatchesEvent(TOGGLE_FAST_BINDING, event)) {
        if (toggleFastRef.current()) event.preventDefault()
        return
      }
      if (!bindingMatchesEvent(CYCLE_EFFORT_BINDING, event)) return
      event.preventDefault()
      cycleEffortRef.current()
    }
    document.addEventListener('keydown', onKeyDown)
    return () => document.removeEventListener('keydown', onKeyDown)
  }, [])

  const reduceMotion = useReducedMotion()
  const renderActionButton = () =>
    isStreaming &&
    // What can't go into the queue either leaves the button to Stop.
    !(
      queueWhileStreaming &&
      !submitBlocked &&
      (hasText || attachments.length > 0)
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
              onClick={submitByHand}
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

  const editor = (
    <ComposerAttachmentsContext.Provider value={attachmentsContext}>
      <LexicalShell
        lexicalEditorRef={lexicalEditorRef}
        ariaLabel={inputLabel}
        onChange={(text) => {
          textRef.current = text
          setHasText(text.trim().length > 0)
          // Emptied again: what comes next can be the page's.
          if (!text.trim()) typedRef.current = false
          if (browseIdRef.current === null) onTextChange?.(text)
          if (pendingSubmitRef.current?.text !== text) setPending(null)
        }}
        onSubmit={submitByHand}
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
  const compactRow = compact && mobileLayout
  const attachInputRef = useRef<HTMLInputElement>(null)

  // A new chat has where it works, and what it may do, in a row under the box;
  // its headline has the folder. Both are gone from there once the first
  // message is on its way, and while a notice asks for another folder.
  const below = showSuggestions && folderRow
  const folderInHeadline = below && !folderInRow
  // In both phone layouts: a message can be sent from either.
  const permissionButton =
    permissionNote || permissionModeDecides ? (
      <PermissionButton
        note={permissionNote}
        mode={permissionModeLoading ? null : permissionMode}
        named={below}
        // A note is explained in the sheet; a mode is picked on its page.
        onOpen={() =>
          openMobileSettings(permissionNote ? 'settings' : 'permissions')
        }
      />
    ) : null
  const permissionPicker = permissionNote ? (
    <PermissionNotePill note={permissionNote} />
  ) : permissionModeDecides ? (
    <PermissionModePicker
      value={permissionMode}
      onChange={onPermissionModeChange}
      disabled={optionsDisabled}
      loading={permissionModeLoading}
    />
  ) : null

  /* The strip on top of the card, at every width: the folder, the branch and,
     at its right end, the harness. A phone gets the same layout as the
     desktop, so its toolbar row keeps room for the agent and the model. */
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
    if (folderInHeadline && folderRequest.part === 'folder') openInHeadline?.()
    else if (showTray && folderRequest.part === 'branch') {
      // After the palette has given the focus back.
      requestAnimationFrame(() => focusProjectControl(trayRef.current))
    }
  }, [folderRequest, showTray, folderInHeadline, openInHeadline])

  const dormant = hasText || attachments.length > 0
  const fillFromSuggestion = (prompt: string) => {
    if (textRef.current.trim()) return
    // What was typed before is gone: these words are the page's.
    typedRef.current = false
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
  }

  return (
    <div
      ref={shell}
      // The chat the person typed in last is where outside text goes when
      // several are open.
      onFocusCapture={() => markComposerUsed(composerId)}
      data-composer-streaming={isStreaming ? 'true' : undefined}
      data-composer-compact={compactRow ? 'true' : undefined}
      // learn-iii-composer: tour anchor (workers/learn-iii). Do not remove.
      className="learn-iii-composer composer-shell relative flex flex-col"
      data-composer-welcome={showSuggestions || undefined}
    >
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
              drop to attach · up to {formatMegabytes(MAX_ATTACHMENT_BYTES)}{' '}
              each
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

          {compactRow ? (
            <div className="flex items-end gap-1 p-1">
              <Button
                variant="quiet"
                size="icon-touch"
                onPointerDown={(event) => event.preventDefault()}
                onClick={() => openMobileSettings('settings')}
                aria-label="attach files, model and settings"
                className="relative"
              >
                <Plus className="size-5 shrink-0" aria-hidden />
              </Button>
              {below ? null : permissionButton}
              <div className="composer-editor-slot min-w-0 flex-1">
                {editor}
              </div>
              <div onPointerDown={(event) => event.preventDefault()}>
                {renderActionButton()}
              </div>
            </div>
          ) : (
            <>
              <div className="composer-editor-slot px-1 pt-1">{editor}</div>

              {/* Tapping a toolbar button must not take the caret: on a phone the
 blur folds the card to one line and drops the keyboard, so the
 tap would land on a surface that just moved. The pickers open on
 click, which a cancelled pointerdown leaves alone. */}
              {/* One row at every phone width, never wrapping. Leading: what
 the message goes out with — the + menu (attach, model,
 permissions, memory, folder), the agent and the model, which
 truncates first. Trailing: mic and send together, where the
 thumb lands. */}
              <div
                className="composer-mobile-toolbar flex min-w-0 flex-nowrap items-center gap-2 px-2 pb-2 sm:hidden"
                onPointerDown={(event) => event.preventDefault()}
              >
                {/* The desktop's outlined +, as big as send beside it. */}
                <Button
                  variant="secondary"
                  size="icon"
                  onClick={() => openMobileSettings('settings')}
                  aria-label="attach files, model and settings"
                  className="relative"
                >
                  <Plus className="size-4 shrink-0" aria-hidden />
                </Button>
                {below ? null : permissionButton}
                {showTray && !below ? null : harnessPicker}
                <ComposerActionsSlot layout="narrow">
                  {agentPicker}
                </ComposerActionsSlot>
                {!harnessControls.model ? null : lockedModel ? (
                  // The narrowest panes shed it like the picker (the
                  // `composer-mobile-model` rule).
                  <span className="composer-mobile-model flex min-w-0 shrink">
                    <LockedModelLabel
                      label={lockedModel.label}
                      hint={lockedModel.hint}
                      className="min-w-0"
                    />
                  </span>
                ) : (
                  <ModelPicker
                    value={model}
                    options={modelOptions}
                    openRequest={modelPickerOpenRequest}
                    thinkingLevel={thinkingLevel}
                    onChange={onModelChange}
                    onThinkingLevelChange={onThinkingLevelChange}
                    speed={speed}
                    onSpeedChange={onSpeedChange}
                    disabled={optionsDisabled || modelLocked}
                    loading={catalogLoading}
                    showRefresh={false}
                    showReasoningEffort={harnessControls.effort}
                    providers={modelProviders}
                    showProviderConfiguration={modelProviders === undefined}
                    triggerAppearance="subtle"
                    className="composer-mobile-model min-w-0 shrink"
                  />
                )}
                <span aria-hidden className="min-w-2 flex-1" />
                {composerActions ? (
                  <div className="flex shrink-0 items-center">
                    <ComposerActionsSlot layout="narrow">
                      {composerActions}
                    </ComposerActionsSlot>
                  </div>
                ) : null}
                {renderActionButton()}
              </div>
            </>
          )}
          {mobileLayout ? (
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

          {/* Desktop toolbar: on the left what the message goes out with —
 attach, then a worker's controls (the judge), the agent, memory and
 permissions, each folding to its icon as the row narrows
 (`.composer-fold`); on the right what answers — the harness and its
 model — then a worker's actions (the mic) and send. */}
          <div className="composer-desktop-toolbar hidden min-w-0 items-center gap-1 px-2 pb-2 sm:flex">
            {/* No `min-w-0`: this group keeps the width of its controls, so
                a narrow row squeezes the model's name and never draws the
                right-hand group over them. */}
            <div className="flex flex-1 items-center gap-1">
              {harnessControls.attachments ? (
                <AttachmentButton
                  onAttach={handleAttach}
                  disabled={inputDisabled}
                />
              ) : null}
              {composerControls ? (
                <span
                  className="composer-fold flex min-w-0 shrink-0 items-center gap-1"
                  data-fold="controls"
                >
                  {composerControls}
                </span>
              ) : null}
              {agentPicker ? (
                <span
                  className="composer-fold flex shrink-0 items-center"
                  data-fold="agent"
                >
                  <ComposerActionsSlot layout="wide">
                    {agentPicker}
                  </ComposerActionsSlot>
                </span>
              ) : null}
              {showMemoryBank && onMemoryBankChange ? (
                <span
                  className="composer-fold flex shrink-0 items-center"
                  data-fold="memory"
                >
                  <BankPicker
                    value={memoryBank ?? null}
                    onChange={onMemoryBankChange}
                    disabled={optionsDisabled}
                  />
                </span>
              ) : null}
              {agentOptions ? (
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
              {/* It folds only here: the row under a new chat's box has room. */}
              {permissionPicker && !below ? (
                <span
                  className="composer-fold flex shrink-0 items-center"
                  data-fold={permissionNote ? 'permission-note' : 'permissions'}
                >
                  {permissionPicker}
                </span>
              ) : null}
            </div>
            <div className="flex min-w-0 items-center justify-end gap-1">
              {showTray && !below ? null : harnessPicker}
              {!harnessControls.model ? null : lockedModel ? (
                <LockedModelLabel
                  label={lockedModel.label}
                  hint={lockedModel.hint}
                  className="max-w-[20rem]"
                />
              ) : (
                <ModelPicker
                  value={model}
                  options={modelOptions}
                  openRequest={modelPickerOpenRequest}
                  thinkingLevel={thinkingLevel}
                  onChange={onModelChange}
                  onThinkingLevelChange={onThinkingLevelChange}
                  speed={speed}
                  onSpeedChange={onSpeedChange}
                  disabled={optionsDisabled || modelLocked}
                  loading={catalogLoading}
                  showRefresh={false}
                  showReasoningEffort={harnessControls.effort}
                  providers={modelProviders}
                  showProviderConfiguration={modelProviders === undefined}
                  triggerAppearance="subtle"
                  className="min-w-0 max-w-[20rem]"
                />
              )}
              <ComposerActionsSlot layout="wide">
                {composerActions}
              </ComposerActionsSlot>
              {/* ONE action button. Mid-stream the slot shows Stop, but the moment
 the composer holds queueable content (text or attachments) it
 flips to send — the editor advertises "queue a message…", and the
 click must queue it, not kill the turn. */}
              {renderActionButton()}
            </div>
          </div>
        </div>
      </div>
      <ComposerPlace
        ref={trayRef}
        below={below}
        strip={showTray}
        folderInRow={folderInRow}
        picker={
          showTray || (hadTray.current && workingDirShown) ? (
            <DirectoryPicker
              {...folderPicker}
              color={projectColor}
              locked={workingDirLocked}
              // Out of sight it takes no request, now or once it is back.
              disabled={
                optionsDisabled ||
                workingDirPending ||
                !showTray ||
                folderInHeadline
              }
              hidden={!showTray || folderInHeadline}
              openRequest={
                folderRequest?.part === 'folder' ? folderRequest.seq : undefined
              }
              triggerAppearance="chip"
              popoverAlign="start"
              className="min-w-0 max-w-[55%] shrink-0 [&>button]:h-7 [&>button]:rounded-md [&>button]:px-2 [&>button]:text-sm [&>button]:text-ink-faint [&>button:hover]:bg-surface-hover [&>button:hover]:text-ink"
            />
          ) : null
        }
        controls={projectControls}
        worktree={worktreeChoice}
        locked={optionsDisabled || workingDirPending}
        error={workingDirError}
        permissions={mobileLayout ? permissionButton : permissionPicker}
      >
        {/* Who answers sits at the strip's right end, opposite where the
            message runs; the card's own row keeps only the model. */}
        {harnessPicker ? (
          <div className="flex shrink-0 items-center [&_button]:h-7 [&_button]:text-sm">
            {harnessPicker}
          </div>
        ) : null}
      </ComposerPlace>
      {/* The prompts stay mounted while a draft exists, faded and inert:
          clearing the draft brings them back where they were. */}
      {showSuggestions && !inputDisabled && !isStreaming ? (
        renderSuggestions ? (
          renderSuggestions({ dormant, fill: fillFromSuggestion })
        ) : (
          <StarterPrompts dormant={dormant} onPick={fillFromSuggestion} />
        )
      ) : null}

      <ChatSettingsSheet
        open={mobileSettingsOpen}
        openAt={settingsPage}
        onOpenChange={setMobileSettingsOpen}
        model={model}
        modelOptions={modelOptions}
        catalogLoading={catalogLoading}
        permissionMode={permissionMode}
        permissionModeLoading={permissionModeLoading}
        showPermissionMode={permissionModeDecides}
        permissionNote={permissionNote}
        thinkingLevel={thinkingLevel}
        speed={speed}
        onSpeedChange={onSpeedChange}
        showMemoryBank={showMemoryBank}
        memoryBank={memoryBank}
        disabled={optionsDisabled}
        modelDisabled={
          modelLocked || lockedModel !== undefined || !harnessControls.model
        }
        onModelChange={onModelChange}
        onMemoryBankChange={onMemoryBankChange}
        onThinkingLevelChange={onThinkingLevelChange}
        onPermissionModeChange={onPermissionModeChange}
        attachDisabled={inputDisabled}
        controls={composerControls}
        agentOptions={agentOptions}
        running={!!isStreaming}
        agentOptionsDisabled={blocked}
        onAttachFiles={
          mobileLayout && harnessControls.attachments
            ? () => {
                // Inside the tap, so the browser lets the picker open.
                attachInputRef.current?.click()
                setMobileSettingsOpen(false)
              }
            : undefined
        }
      />
    </div>
  )
}
