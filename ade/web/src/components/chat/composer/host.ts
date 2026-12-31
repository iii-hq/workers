/**
 * What a chat composer needs from the chat around it. `ChatView` builds one
 * `ComposerHost` and `ChatComposer` hands it to the composer on screen, so
 * another composer can take its place without the chat changing. A composer
 * takes the chat's state from here; only the shared pickers it draws
 * (`ComposerModelPicker`, `ChatSettingsSheet`) still read the conversations
 * context themselves.
 *
 * The rules a composer keeps, because they protect what people wrote:
 * - `draft` is a seed, read once on mount. After that the composer owns the
 *   live text and chips and reports every change at once: no debounce, and
 *   nothing on unmount. The host gives text back by writing the draft and
 *   remounting the composer, and a late report would overwrite it.
 *   Text is composer markdown (`lexical/composer-markdown`), the format every
 *   saved draft is already in.
 * - After a send it reports empty text, then empty attachments with reason
 *   `submit`, in the same tick. Reason `remove` would delete the files the
 *   message carries.
 * - A queued message being edited is not the draft: its text and chips are
 *   never reported through `draft`.
 * - Unless `chat.externalInput` is false, it takes part in the insert bus
 *   (`lib/composer-insert`), which is how other surfaces and worker pages
 *   reach it: `registerComposer(composerId, sessionId)` with both ids (without
 *   the session, `host.chat.compose({ sessionId })` finds no composer),
 *   `markComposerUsed` on focus, and the insert, attach and focus listeners,
 *   each with `composerId` (without it they hear every chat's inserts). An
 *   insert with `submit` that arrives while the person is writing goes out as
 *   a message of its own and leaves their draft alone. Either way it waits
 *   until the composer can send and has a model, whatever `holdSubmit` says;
 *   beside a draft it is kept in `send.heldSends` meanwhile.
 * - The model, folder, memory and permissions are fixed for a running turn:
 *   their controls are disabled while `send.streaming` or `chat.blocked`. An
 *   ACP agent's own options stay open and apply from the next message.
 */
import type { ReactNode } from 'react'
import type { DraftAttachmentChange } from '@/lib/attachments/draft-attachments'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import type { ProjectColor } from '@/lib/backend/projects'
import type { PermissionNote } from '@/lib/chat-permissions'
import type { FileMentionRef } from '@/lib/file-mention-token'
import type { FileSearchFn } from '@/lib/file-search'
import type { FunctionEntry } from '@/lib/functions'
import type { HarnessCapabilities } from '@/lib/harnesses'
import type { MentionSearchContext } from '@/lib/mentions/types'
import type { ProviderListEntry } from '@/lib/models-catalog'
import type {
  Attachment,
  ModelId,
  ModelOption,
  SpeedLevel,
  ThinkingLevel,
} from '@/types/chat'
import type { AgentInMenu } from '../AgentProfilePicker'
import type { AgentOptionsHandle } from '../agent-options/use-agent-options'
import type { WorktreePickerOptions } from '../DirectoryPicker'
import type { FolderRequest } from '../folder-request'
import type { ProviderOptionSelection } from '../model-picker/lib/types'
import type { HarnessChoice } from '../model-picker/types'

/** Why a held send did not go out: what it waited for failed, the chat came
 *  into a block that does not end by itself, or another composer took this
 *  one's place first. */
export type HeldDropReason = 'failed' | 'blocked' | 'replaced'

/** A list of models that has not come by then is not waited for any longer. */
export const MODELS_LOAD_WITHIN_MS = 15_000
/** The chat takes its model a moment after the list is there. */
export const NO_MODEL_AFTER_MS = 1_000

/**
 * One message as it leaves the composer: the text trimmed, and each chip's
 * `offset` measured in that text on every send, never carried over.
 */
export interface ComposerSubmitPayload {
  text: string
  attachments: Attachment[]
}

/** The conversation the composer writes into, and how it presents itself. */
export interface ComposerChatHost {
  sessionId: string
  /** The composer's address on the insert bus. */
  composerId: string
  /** Takes inserts, attachments and focus requests from other surfaces. */
  externalInput: boolean
  /** The conversation's harness; absent while there is no harness catalogue. */
  harness?: string
  /** The controls that harness takes; absent = every control. */
  capabilities?: HarnessCapabilities
  /** The chat cannot be used at all: editor and send are locked. */
  blocked: boolean
  blockedPlaceholder?: string
  idlePlaceholder?: string
  /** The editor's accessible name when it is not the chat's own composer. */
  inputLabel?: string
  autoFocus: boolean
  /** On a phone, one row (a side chat). */
  compact?: boolean
  /** Offer starter prompts under an empty composer. */
  showSuggestions: boolean
  /** Shown at the top of the card: a side chat's quote. */
  header?: ReactNode
}

/** The unsent message: a seed on mount, then reports of each change. */
export interface ComposerDraftHost {
  initialText?: string
  /**
   * One with an `offset` goes back to that place in the text: a message that
   * could not be sent. The place is for the mount only, so the composer then
   * reports its files without it (reason `hydrate`).
   */
  initialAttachments?: Attachment[]
  /** What the host learned about chips since: server ids, bytes, thumbnails. */
  syncedAttachments?: Attachment[]
  onTextChange: (text: string) => void
  onAttachmentsChange: (
    attachments: Attachment[],
    change: DraftAttachmentChange,
  ) => void
}

/**
 * Which model answers, how hard it thinks and how fast. A composer gives it to
 * `ComposerModelPicker` and only decides where that sits. The harness is part
 * of the same choice: `harnesses` has all of them.
 */
export interface ComposerModelsHost {
  selected: ModelId | null
  options: ModelOption[]
  loading?: boolean
  /** The picker's groups when the harness brings its own model list. */
  providers?: ProviderListEntry[]
  /** Increment to open the picker from elsewhere. */
  openRequest?: number
  /** What the picker then searches for; empty shows its list. */
  openQuery?: string
  /** The model cannot be changed, on top of a running turn's lock. */
  locked: boolean
  /** A side chat's lock: the label shown instead of the picker, and why. */
  fixed?: { label: string; hint: string }
  onSelect: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  thinkingLevel: ThinkingLevel
  onThinkingLevelChange: (next: ThinkingLevel) => void
  speed?: SpeedLevel
  /** Absent hides the speed switch. */
  onSpeedChange?: (next: SpeedLevel) => void
  /** What was chosen beside effort and speed; see `Conversation.modelOptions`. */
  modelOptions?: ProviderOptionSelection[]
  /** Absent hides those options. */
  onModelOptionsChange?: (next: ProviderOptionSelection[]) => void
  /** Why the agent did not take an option that was clicked. */
  optionsError?: string | null
  /** Every harness, to pick from; absent without a harness catalogue. */
  harnesses?: HarnessChoice
  /** Why the model is set for this chat (its agent profile), in a sentence. */
  lockedReason?: string | null
  /** A picked model is being checked: the picker stays open and takes nothing. */
  switching?: boolean
}

/**
 * What the `@` menu offers besides files. The `/` menu reads its own list, for
 * `chat.harness` and with `/compact` when `chat.capabilities` has it.
 */
export interface ComposerCommandsHost {
  functions?: FunctionEntry[]
  /** Where worker mention searches (`@kanban:…`) are asked from. */
  mentionContext?: MentionSearchContext
  /**
   * The title of a chat dragged in from the chat list; `undefined` for one that
   * is not known. Absent = no chat can be dropped here.
   */
  chatTitle?: (id: string) => string | undefined
}

/** Files the message can name, and the folder it runs in. */
export interface ComposerFilesHost {
  search?: FileSearchFn
  /** Opens a mentioned file; absent = a click only selects its pill. */
  onOpenMention?: (ref: FileMentionRef) => void
  folder: {
    shown: boolean
    /** Its worker is still being probed: hold the place, disabled. */
    pending: boolean
    value: string | null
    /** What is wrong with the folder (gone, can't be reached): the row says it. */
    error?: string | null
    /** Off once the chat has started: the folder is in the Context pane then. */
    row: boolean
    /** An ask from the palette to change the folder or the branch here. */
    request?: FolderRequest
    fallback?: string | null
    color?: ProjectColor
    noProject?: { selected: boolean; onSelect: () => void }
    worktrees?: WorktreePickerOptions
    onChange: (next: string) => void
  }
}

/** Sending, stopping, and when neither is possible. */
export interface ComposerSendHost {
  /**
   * Hands a message over; the composer clears itself. Never call it while
   * `chat.blocked` or `submitBlocked`: the message would be dropped without a
   * word. Most messages the chat turns away come back as the draft. Two don't,
   * and only leave a notice: one sent without a model, and one the queue
   * refused.
   */
  submit: (payload: ComposerSubmitPayload) => void
  stop: () => void
  /** A turn is running. */
  streaming: boolean
  /** A stop was asked for and has not landed yet. */
  stopping: boolean
  /** A message sent during a turn is queued. False: the composer refuses it. */
  queueWhileStreaming: boolean
  /** Sending is not possible right now; typing is. */
  submitBlocked: boolean
  /**
   * The person's own send that `submitBlocked` stops waits, its text left in
   * the editor, and goes once the composer can send, unless the draft was
   * changed since: then it is theirs to send again. While the models are still
   * being read it waits for those too.
   */
  holdSubmit: boolean
  /** A message before this one is still on its way. A text a page asks to send
   *  waits beside the draft then, not in the editor, where typing would call it
   *  off. */
  insertsWait?: boolean
  /** Counts up when what a held send waited for did not happen (a model
   *  switch that failed): the send is off, its text stays in the editor. */
  dropHeld?: number
  /** A held send is off, because of `dropHeld`, because the chat came into a
   *  block that `holdSubmit` does not wait for, or because the composer went
   *  away. Say so: nothing went out. */
  onHeldDropped?: (why: HeldDropReason) => void
  /**
   * Where inserts that send themselves wait beside a draft. The host's, so
   * replacing the composer does not lose them.
   */
  heldSends: { readonly current: string[] }
  /**
   * Claims a send decided before the composer mounted, once: the text it was
   * decided for. Ask only when the composer can send and has a model, since
   * asking uses the claim up, and send only if the draft still is that text.
   */
  claimDraftSend: () => string | undefined
}

/** Messages waiting for the running turn, as the composer edits them. */
export interface ComposerQueueHost {
  /**
   * Editable messages, oldest first. When the one being edited is no longer
   * here, it was delivered: drop the copy, or it is sent twice.
   */
  messages: Array<{ id: string; text: string; attachments: Attachment[] }>
  /** Send the edit, or remove the message (`null`). */
  onEdit: (id: string, payload: ComposerSubmitPayload | null) => void
  /** Take it out of the queue; `false` = it stayed or already went: drop the copy. */
  onReserve: (id: string) => Promise<boolean>
  /** Left unchanged: put it back. */
  onRelease: (id: string) => void
  /** The composer went away holding it: keep what the person typed. */
  onAbandon: (id: string, payload: ComposerSubmitPayload) => void
}

/** The per-chat choices beside the model. */
export interface ComposerOptionsHost {
  /** "Chat options", where a composer has them. */
  menu: {
    /**
     * False: only files and commands are behind "+" (a side chat has its model
     * and its permissions, no more).
     */
    shown: boolean
    /** Increment to open them from elsewhere. */
    openRequest?: number
  }
  permissions: {
    /** False: this chat doesn't offer the choice. */
    shown: boolean
    mode: PermissionMode
    loading: boolean
    /** What holds in a chat the mode does not decide, shown in its place. */
    note?: PermissionNote | null
    onChange: (next: PermissionMode) => void
  }
  memory: {
    /** False: this chat doesn't offer the choice. */
    shown: boolean
    bank: string | null
    onChange: (next: string | null) => void
  }
  /** An ACP agent's own mode and options. */
  agent?: AgentOptionsHandle | null
  /**
   * The agent picker and the workers' `agent` controls. It also applies the
   * chat's default agent, so mount it once and keep it mounted. With
   * `inMenu` the chat's options list the agent too, and the picker's own
   * button goes while there is nothing to choose.
   */
  agentPicker?: (inMenu?: AgentInMenu) => ReactNode
}

/** What workers add (`host.chat.registerComposerAction` / `…Control`). */
export interface ComposerWorkersHost {
  /** Buttons beside send. They hold state (a microphone): mount each once. */
  actions?: ReactNode
  /**
   * Starts dictation at the caret, by the voice worker's own command; absent
   * while it is switched off or nobody listens. Without that worker it offers
   * to install it (`installs`), the only way there: the box has no microphone.
   */
  dictate?: { run: () => void; installs: boolean }
  /** Controls beside the model picker. */
  controls?: ReactNode
  /** Controls that belong to the folder (its branch). */
  projectControls?: ReactNode
}

export interface ComposerHost {
  chat: ComposerChatHost
  draft: ComposerDraftHost
  models: ComposerModelsHost
  commands: ComposerCommandsHost
  files: ComposerFilesHost
  send: ComposerSendHost
  /** Absent when the backend cannot take a message back out of its queue. */
  queue?: ComposerQueueHost
  /** Which queued message the composer holds; `null` = the draft. */
  onBrowseQueued: (id: string | null) => void
  /**
   * The queue's Edit: load this message, unless the composer holds text or
   * chips of the person's own (the same goes for ↑ and ↓). A new `nonce` is a
   * new request; one already here on mount was answered before.
   */
  editQueuedRequest?: { id: string; nonce: number }
  options: ComposerOptionsHost
  workers: ComposerWorkersHost
}
