import type { ComponentProps } from 'react'
import type { Composer } from '../Composer'
import type { ComposerHost } from './host'

type LexicalComposerProps = ComponentProps<typeof Composer>

/**
 * Props the chat has never passed: they are for stories, tests and embedded
 * uses. Named here so that every other prop has to be mapped below.
 */
type NotFromTheChat = 'initialContent'

/** Every prop as a required key, so one that is forgotten fails to compile. */
type MappedProps = {
  [K in keyof Required<
    Omit<LexicalComposerProps, NotFromTheChat>
  >]: LexicalComposerProps[K]
}

/** The connection layer as the Lexical composer's own props. */
export function lexicalComposerProps(host: ComposerHost): MappedProps {
  const { chat, draft, models, commands, files, send, queue } = host
  const { permissions, memory } = host.options
  return {
    sessionId: chat.sessionId,
    attachmentSessionId: chat.sessionId,
    composerId: chat.composerId,
    externalInput: chat.externalInput,
    harness: chat.harness,
    harnessControls: chat.capabilities,
    blocked: chat.blocked,
    blockedPlaceholder: chat.blockedPlaceholder,
    idlePlaceholder: chat.idlePlaceholder,
    inputLabel: chat.inputLabel,
    autoFocus: chat.autoFocus,
    compact: chat.compact,
    showSuggestions: chat.showSuggestions,
    header: chat.header,

    initialText: draft.initialText,
    onTextChange: draft.onTextChange,
    initialAttachments: draft.initialAttachments,
    onAttachmentsChange: draft.onAttachmentsChange,
    syncedAttachments: draft.syncedAttachments,

    model: models.selected,
    modelOptions: models.options,
    catalogLoading: models.loading,
    modelProviders: models.providers,
    modelPickerOpenRequest: models.openRequest,
    settingsRequest: host.options.menu.openRequest,
    modelPickerOpenQuery: models.openQuery,
    modelLocked: models.locked,
    lockedModel: models.fixed,
    onModelChange: models.onSelect,
    thinkingLevel: models.thinkingLevel,
    onThinkingLevelChange: models.onThinkingLevelChange,
    speed: models.speed,
    onSpeedChange: models.onSpeedChange,
    modelOptionChoices: models.modelOptions,
    onModelOptionsChange: models.onModelOptionsChange,
    modelOptionsError: models.optionsError,
    harnessChoice: models.harnesses,
    modelLockedReason: models.lockedReason,
    modelSwitching: models.switching,

    functionEntries: commands.functions,
    mentionContext: commands.mentionContext,
    chatTitle: commands.chatTitle,

    searchFiles: files.search,
    onOpenFileMention: files.onOpenMention,
    showWorkingDir: files.folder.shown,
    workingDirPending: files.folder.pending,
    workingDir: files.folder.value,
    workingDirError: files.folder.error,
    folderRow: files.folder.row,
    folderRequest: files.folder.request,
    defaultWorkingDir: files.folder.fallback,
    projectColor: files.folder.color,
    workingDirNoProject: files.folder.noProject,
    worktreePicker: files.folder.worktrees,
    onWorkingDirChange: files.folder.onChange,
    workingDirLocked: false,

    onSubmit: send.submit,
    onStop: send.stop,
    isStreaming: send.streaming,
    stopping: send.stopping,
    queueWhileStreaming: send.queueWhileStreaming,
    submitBlocked: send.submitBlocked,
    holdSubmit: send.holdSubmit,
    insertsWait: send.insertsWait,
    dropHeld: send.dropHeld,
    onHeldDropped: send.onHeldDropped,
    heldSends: send.heldSends,
    claimDraftSend: send.claimDraftSend,

    queuedForEdit: queue?.messages,
    onEditQueued: queue?.onEdit,
    onReserveQueued: queue?.onReserve,
    onReleaseQueued: queue?.onRelease,
    onAbandonQueued: queue?.onAbandon,
    onBrowseChange: host.onBrowseQueued,
    editQueuedRequest: host.editQueuedRequest,

    permissionMode: permissions.mode,
    permissionModeLoading: permissions.loading,
    showPermissionMode: permissions.shown,
    permissionNote: permissions.note,
    onPermissionModeChange: permissions.onChange,
    showMemoryBank: memory.shown,
    memoryBank: memory.bank,
    onMemoryBankChange: memory.onChange,
    agentOptions: host.options.agent,
    agentPicker: host.options.agentPicker,

    composerActions: host.workers.actions,
    onDictate: host.workers.dictate,
    composerControls: host.workers.controls,
    projectControls: host.workers.projectControls,
  }
}
