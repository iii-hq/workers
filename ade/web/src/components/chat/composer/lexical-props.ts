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
    suggestion: chat.suggestion,
    inputLabel: chat.inputLabel,
    autoFocus: chat.autoFocus,
    compact: chat.compact,
    showSuggestions: chat.showSuggestions,
    renderSuggestions: chat.renderSuggestions,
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
    modelLocked: models.locked,
    lockedModel: models.fixed,
    onModelChange: models.onSelect,
    thinkingLevel: models.thinkingLevel,
    onThinkingLevelChange: models.onThinkingLevelChange,
    speed: models.speed,
    onSpeedChange: models.onSpeedChange,
    harnessPicker: models.harnessPicker,

    functionEntries: commands.functions,
    mentionContext: commands.mentionContext,
    chatTitle: commands.chatTitle,

    searchFiles: files.search,
    onOpenFileMention: files.onOpenMention,
    showWorkingDir: files.folder.shown,
    workingDirPending: files.folder.pending,
    workingDir: files.folder.value,
    defaultWorkingDir: files.folder.fallback,
    projectColor: files.folder.color,
    workingDirNoProject: files.folder.noProject,
    worktreePicker: files.folder.worktrees,
    onWorkingDirChange: files.folder.onChange,
    workingDirLocked: false,
    workingDirError: files.folder.error,
    folderRow: files.folder.row,
    worktreeChoice: files.folder.worktree,
    folderRequest: files.folder.request,
    folderInRow: files.folder.inRow,
    openInHeadline: files.folder.openInHeadline,

    onSubmit: send.submit,
    onSubmitInBackground: send.submitInBackground,
    newChat: send.newChat,
    onStop: send.stop,
    isStreaming: send.streaming,
    stopping: send.stopping,
    queueWhileStreaming: send.queueWhileStreaming,
    submitBlocked: send.submitBlocked,
    holdSubmit: send.holdSubmit,
    insertsWait: send.insertsWait,
    dropHeld: send.dropHeld,
    onHeldDropped: send.onHeldDropped,
    onHeld: send.onHeld,
    heldSends: send.heldSends,
    claimDraftSend: send.claimDraftSend,
    onSentByHand: send.onSentByHand,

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
    onPermissionModeChange: permissions.onChange,
    permissionNote: permissions.note,
    showMemoryBank: memory.shown,
    memoryBank: memory.bank,
    onMemoryBankChange: memory.onChange,
    agentOptions: host.options.agent,
    agentPicker: host.options.agentPicker,

    composerActions: host.workers.actions,
    composerControls: host.workers.controls,
    projectControls: host.workers.projectControls,
  }
}
