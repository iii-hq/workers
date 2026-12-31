import type { ComponentProps } from 'react'
import type { Composer } from '../../../Composer'
import type { ComposerHost } from '../../host'
import { RichComposer } from '../RichComposer'

type Props = ComponentProps<typeof Composer>
const nothing = () => {}

/** The rich composer under the classic one's props, so its tests run on both. */
export function RichComposerFromProps({
  options,
  ...props
}: Props & { options?: Partial<ComposerHost['options']> }) {
  const host: ComposerHost = {
    chat: {
      sessionId: props.sessionId ?? 'chat',
      composerId: props.composerId ?? 'composer',
      externalInput: props.externalInput ?? true,
      harness: props.harness,
      capabilities: props.harnessControls,
      blocked: props.blocked ?? false,
      blockedPlaceholder: props.blockedPlaceholder,
      idlePlaceholder: props.idlePlaceholder,
      inputLabel: props.inputLabel,
      autoFocus: props.autoFocus ?? false,
      compact: props.compact,
      showSuggestions: props.showSuggestions ?? false,
      header: props.header,
    },
    draft: {
      initialText: props.initialText,
      initialAttachments: props.initialAttachments,
      syncedAttachments: props.syncedAttachments,
      onTextChange: props.onTextChange ?? nothing,
      onAttachmentsChange: props.onAttachmentsChange ?? nothing,
    },
    models: {
      selected: props.model,
      options: props.modelOptions,
      loading: props.catalogLoading,
      providers: props.modelProviders,
      openRequest: props.modelPickerOpenRequest,
      locked: props.modelLocked ?? false,
      fixed: props.lockedModel,
      onSelect: props.onModelChange,
      thinkingLevel: props.thinkingLevel,
      onThinkingLevelChange: props.onThinkingLevelChange,
      speed: props.speed,
      onSpeedChange: props.onSpeedChange,
      openQuery: props.modelPickerOpenQuery,
      modelOptions: props.modelOptionChoices,
      onModelOptionsChange: props.onModelOptionsChange,
      optionsError: props.modelOptionsError,
      harnesses: props.harnessChoice,
      lockedReason: props.modelLockedReason,
      switching: props.modelSwitching,
    },
    commands: {
      functions: props.functionEntries,
      mentionContext: props.mentionContext,
      chatTitle: props.chatTitle,
    },
    files: {
      search: props.searchFiles,
      onOpenMention: props.onOpenFileMention,
      folder: {
        shown: props.showWorkingDir ?? false,
        pending: props.workingDirPending ?? false,
        value: props.workingDir ?? null,
        fallback: props.defaultWorkingDir,
        color: props.projectColor,
        noProject: props.workingDirNoProject,
        worktrees: props.worktreePicker,
        error: props.workingDirError,
        row: props.folderRow ?? true,
        request: props.folderRequest,
        onChange: props.onWorkingDirChange ?? nothing,
      },
    },
    send: {
      submit: props.onSubmit,
      stop: props.onStop ?? nothing,
      streaming: props.isStreaming ?? false,
      stopping: props.stopping ?? false,
      queueWhileStreaming: props.queueWhileStreaming ?? false,
      submitBlocked: props.submitBlocked ?? false,
      holdSubmit: props.holdSubmit ?? false,
      insertsWait: props.insertsWait,
      dropHeld: props.dropHeld,
      onHeldDropped: props.onHeldDropped,
      heldSends: props.heldSends ?? OWN_HELD_SENDS,
      claimDraftSend: props.claimDraftSend ?? (() => undefined),
    },
    queue: props.onEditQueued
      ? {
          messages: props.queuedForEdit ?? [],
          onEdit: props.onEditQueued,
          onReserve: props.onReserveQueued ?? (async () => true),
          onRelease: props.onReleaseQueued ?? nothing,
          onAbandon: props.onAbandonQueued ?? nothing,
        }
      : undefined,
    onBrowseQueued: props.onBrowseChange ?? nothing,
    editQueuedRequest: props.editQueuedRequest,
    options: {
      menu: { shown: props.externalInput ?? true },
      permissions: {
        shown: props.showPermissionMode ?? true,
        mode: props.permissionMode,
        loading: props.permissionModeLoading ?? false,
        note: props.permissionNote,
        onChange: props.onPermissionModeChange,
      },
      memory: {
        shown: props.showMemoryBank ?? false,
        bank: props.memoryBank ?? null,
        onChange: props.onMemoryBankChange ?? nothing,
      },
      agent: props.agentOptions,
      agentPicker: props.agentPicker,
      ...options,
    },
    workers: {
      actions: props.composerActions,
      dictate: props.onDictate,
      controls: props.composerControls,
      projectControls: props.projectControls,
    },
  }
  return <RichComposer host={host} />
}

const OWN_HELD_SENDS = { current: [] as string[] }
