import { Plus, TriangleAlert, X } from '@iii-workers/icons'
import {
  type PointerEvent,
  type ReactNode,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { PermissionModePicker } from '@/components/permissions/PermissionModePicker'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import {
  formatMegabytes,
  MAX_ATTACHMENT_BYTES,
} from '@/lib/attachments/from-files'
import { requestsRule } from '@/lib/backend/acp-options'
import { markComposerUsed } from '@/lib/composer-insert'
import { ALL_HARNESS_CAPABILITIES } from '@/lib/harnesses'
import { formatMention } from '@/lib/mentions/token'
import { keptReference } from '@/lib/pasted-keys/store'
import { useSendKey } from '@/lib/send-key'
import { cn } from '@/lib/utils'
import { AttachmentButton } from '../../AttachmentButton'
import { GENERIC_COMPOSER_PLACEHOLDER } from '../../agent-defaults'
import { AgentOptionsMenu } from '../../agent-options/AgentOptionsMenu'
import { BankPicker } from '../../BankPicker'
import { ChatSettingsSheet } from '../../ChatSettingsSheet'
import { ComposerModelPicker } from '../../ComposerModelPicker'
import { composerCardClass } from '../../composer-chrome'
import { stageComposerHandoff } from '../../composer-handoff'
import { animateComposerHeight } from '../../composer-height'
import { DirectoryPicker } from '../../DirectoryPicker'
import { usePastedKeysInDraft } from '../../pasted-keys/use-pasted-keys'
import { useSecretCommand } from '../../pasted-keys/use-secret-command'
import { StarterPrompts } from '../../StarterPrompts'
import { mentionDroppedChat, useFileDrop } from '../../use-file-drop'
import { useModelChords } from '../../use-model-chords'
import type { ComposerHost } from '../host'
import { ComposerMenu, type ComposerMenuHandle } from './ComposerMenu'
import { DraftEditor, type DraftEditorHandle } from './DraftEditor'
import { SendButton } from './SendButton'
import { appendReference, insertReference } from './secret-reference'
import { useDraftState } from './use-draft-state'
import '../../conversation-design.css'

/** A control that folds to its icon in a narrow pane (`.composer-fold`). */
function Fold({ name, children }: { name: string; children: ReactNode }) {
  return (
    <span
      className="composer-fold flex shrink-0 items-center gap-1"
      data-fold={name}
    >
      {children}
    </span>
  )
}

/**
 * A finger on a button must not take the caret: that drops the keyboard and
 * moves the button away. A press in something the button opened, which React
 * hands up here too, is that thing's own.
 */
function keepCaret(event: PointerEvent<HTMLElement>): void {
  if (event.currentTarget.contains(event.target as Node)) event.preventDefault()
}

/** The TipTap composer, behind the same host as the classic one. */
export function RichComposer({ host }: { host: ComposerHost }) {
  const { chat, models, files, send, options, workers } = host
  const capabilities = chat.capabilities ?? ALL_HARNESS_CAPABILITIES
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const sendKey = useSendKey()
  const shellRef = useRef<HTMLDivElement>(null)
  const cardRef = useRef<HTMLDivElement>(null)
  const slotRef = useRef<HTMLDivElement>(null)
  const editorRef = useRef<DraftEditorHandle>(null)
  const menuRef = useRef<ComposerMenuHandle>(null)
  const fileInputRef = useRef<HTMLInputElement>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)

  // A phone's one row, and the narrowest panes, keep the model picker in the
  // settings sheet only: a request to open it opens that.
  const oneRow = phone && chat.compact === true
  const { openRequest } = models
  const answered = useRef(openRequest)
  useEffect(() => {
    if (answered.current === openRequest) return
    answered.current = openRequest
    const picker = shellRef.current?.querySelector('.composer-mobile-model')
    const hidden = picker && getComputedStyle(picker).display === 'none'
    if (oneRow || (phone && hidden)) setSettingsOpen(true)
  }, [openRequest, phone, oneRow])

  // A pasted key becomes a chip above the draft, and a secret only its name.
  const pastedKeys = usePastedKeysInDraft({
    shell: shellRef,
    sessionId: chat.sessionId,
    enabled: chat.keepsKeysOut === undefined ? false : chat.keepsKeysOut,
    draft: () => editorRef.current?.read().text ?? '',
    append: (text) => appendReference(editorRef.current, text),
    insert: (text) => insertReference(editorRef.current, text),
    // Like any other change of the draft.
    onCaught: () => state.callOff(),
  })
  const state = useDraftState(host, editorRef, pastedKeys.holdsSend)
  // The menu and the height follow the editor on the page.
  const [editor, setEditor] =
    useState<ReturnType<DraftEditorHandle['editor']>>(null)
  useLayoutEffect(() => {
    if (editor && !editor.isDestroyed && slotRef.current) {
      return animateComposerHeight(slotRef.current, editor.view.dom)
    }
  }, [editor])

  const slash = useSecretCommand(host.commands.slash, pastedKeys.addSecret)
  const secrets = pastedKeys.addSecret && {
    names: pastedKeys.names,
    refer: (name: string) =>
      pastedKeys.names.includes(name)
        ? pastedKeys.referTo(name)
        : insertReference(editorRef.current, keptReference(name)),
    add: pastedKeys.addSecret,
  }

  const submit = () =>
    state.submit(() => {
      // The sent bubble forms out of where the words were.
      const rect = shellRef.current
        ?.querySelector('.composer-editor > :first-child')
        ?.getBoundingClientRect()
      stageComposerHandoff(rect && rect.width > 0 ? rect : null)
    })

  // An agent with rules of its own about requests shows those instead.
  const { permissions } = options
  const modeDecides =
    permissions.shown && !(options.agent && requestsRule(options.agent.view))
  // The running turn keeps the options it started with.
  const locked = send.streaming || chat.blocked
  useModelChords(shellRef, models, {
    enabled: !(locked || models.locked || models.fixed),
    effort: capabilities.model && capabilities.effort,
  })
  const dragging = useFileDrop({
    anchorRef: shellRef,
    disabled: state.blocked,
    onFiles: (picked, folders) => void state.attachFiles(picked, folders),
    ...mentionDroppedChat({
      sessionId: chat.sessionId,
      chatTitle: host.commands.chatTitle,
      mention: (provider, id) =>
        editorRef.current?.mention(formatMention(provider, id)),
    }),
  })

  const openFile = files.onOpenMention
  const chips = useMemo(
    () => ({ attachments: state.files, openFile }),
    [state.files, openFile],
  )
  const placeholder = chat.blocked
    ? (chat.blockedPlaceholder ?? 'chat unavailable…')
    : send.streaming
      ? send.queueWhileStreaming
        ? 'Queue a message…'
        : 'Generating a response…'
      : (chat.idlePlaceholder ?? GENERIC_COMPOSER_PLACEHOLDER)

  const { folder } = files
  const tray = folder.shown || folder.pending

  const draftEditor = (
    <DraftEditor
      ref={editorRef}
      onEditor={setEditor}
      initialText={host.draft.initialText ?? ''}
      initialChips={host.draft.initialAttachments ?? []}
      placeholder={placeholder}
      ariaLabel={chat.inputLabel ?? 'message composer'}
      disabled={state.blocked}
      autoFocus={chat.autoFocus && !state.blocked}
      chips={chips}
      keys={{
        sendKey,
        submit,
        menu: (event) => menuRef.current?.onKey(event) ?? false,
        history: state.history,
      }}
      onChange={state.onEditorChange}
      onPaste={state.onPaste}
      onCopy={state.onCopy}
    />
  )
  const sendButton = (
    <SendButton
      streaming={send.streaming}
      stopping={send.stopping}
      hasContent={state.hasContent}
      queues={send.queueWhileStreaming}
      waits={state.waits}
      disabled={state.blocked || (send.submitBlocked && !send.holdSubmit)}
      onSend={submit}
      onStop={send.stop}
    />
  )
  const settingsButton = (
    <Button
      variant="secondary"
      size={oneRow ? 'icon-touch' : 'icon-lg'}
      onPointerDown={keepCaret}
      onClick={() => setSettingsOpen(true)}
      aria-label="attach files, model and settings"
    >
      <Plus aria-hidden />
    </Button>
  )
  const modelPicker = (
    <ComposerModelPicker
      {...models}
      capabilities={capabilities}
      disabled={locked}
      layout={phone ? 'narrow' : 'wide'}
    />
  )

  return (
    <div
      ref={shellRef}
      {...pastedKeys.capture}
      onFocusCapture={() => markComposerUsed(chat.composerId)}
      data-composer="rich"
      data-composer-streaming={send.streaming || undefined}
      data-composer-compact={oneRow || undefined}
      data-composer-welcome={chat.showSuggestions || undefined}
      // learn-iii-composer: tour anchor (workers/learn-iii). Do not remove.
      className="learn-iii-composer composer-shell relative"
    >
      {tray ? (
        <div className="composer-tray flex min-w-0 items-center gap-2 text-sm text-ink-faint">
          <div className="flex min-w-0 flex-1 items-center gap-0.5">
            <DirectoryPicker
              value={folder.value}
              color={folder.color}
              onChange={folder.onChange}
              locked={false}
              disabled={locked || folder.pending}
              defaultDir={folder.fallback}
              worktrees={folder.worktrees}
              noProject={folder.noProject}
              triggerAppearance="chip"
              popoverAlign="start"
              className="min-w-0 max-w-[55%] shrink-0"
            />
            {workers.projectControls}
          </div>
          {models.harnessPicker}
        </div>
      ) : null}
      <div className="relative">
        <ComposerMenu
          ref={menuRef}
          editor={editor}
          frameRef={cardRef}
          harness={chat.harness}
          compact={capabilities.compact}
          commands={{ ...host.commands, slash }}
          secrets={secrets}
          files={files}
          onNotice={state.say}
        />
        <div
          ref={cardRef}
          className={cn(
            'composer-card relative',
            composerCardClass,
            dragging && 'ring-3 ring-ring/50',
          )}
        >
          {dragging ? (
            <p className="border-b border-border px-3 py-2 text-center text-xs text-ink-faint">
              {dragging === 'chat'
                ? 'Drop to mention this chat'
                : `Drop to attach, up to ${formatMegabytes(MAX_ATTACHMENT_BYTES)} each`}
            </p>
          ) : state.notice ? (
            <div
              role="alert"
              className="flex items-start gap-2 border-b border-border py-1.5 pr-1.5 pl-3 text-sm text-ink"
            >
              <TriangleAlert
                aria-hidden
                className="mt-1 size-4 shrink-0 text-warn"
              />
              <p className="min-w-0 flex-1 py-0.5 text-pretty">
                {state.notice}
              </p>
              <IconButton
                label="Dismiss notice"
                tooltip={false}
                size="sm"
                onClick={state.dismissNotice}
              >
                <X aria-hidden />
              </IconButton>
            </div>
          ) : null}
          {chat.header}
          {pastedKeys.strip}
          {/* The editor keeps its place in both layouts, or it would start
              over when a phone is turned. */}
          <div className={oneRow ? 'flex items-end gap-1 p-1' : undefined}>
            {oneRow ? settingsButton : null}
            <div
              ref={slotRef}
              className={cn('composer-editor-slot', oneRow && 'min-w-0 flex-1')}
            >
              {draftEditor}
            </div>
            {oneRow ? (
              <span className="flex" onPointerDown={keepCaret}>
                {sendButton}
              </span>
            ) : (
              <div
                className={cn(
                  'flex min-w-0 items-center gap-1 px-2 pb-2',
                  // The desktop's controls fold to icons as the pane narrows.
                  phone
                    ? 'composer-mobile-toolbar'
                    : 'composer-desktop-toolbar',
                )}
                onPointerDown={phone ? keepCaret : undefined}
              >
                {phone ? (
                  settingsButton
                ) : capabilities.attachments ? (
                  <AttachmentButton
                    onAttach={state.attach}
                    disabled={state.blocked}
                  />
                ) : null}
                {tray ? null : models.harnessPicker}
                {modelPicker}
                {!phone && workers.controls ? (
                  <Fold name="controls">{workers.controls}</Fold>
                ) : null}
                {options.agentPicker ? (
                  <Fold name="agent">{options.agentPicker}</Fold>
                ) : null}
                {!phone && options.memory.shown ? (
                  <Fold name="memory">
                    <BankPicker
                      value={options.memory.bank}
                      onChange={options.memory.onChange}
                      disabled={locked}
                    />
                  </Fold>
                ) : null}
                {!phone && options.agent ? (
                  <Fold name="agent-options">
                    <AgentOptionsMenu
                      options={options.agent}
                      running={send.streaming}
                      permissionMode={
                        permissions.shown && !permissions.loading
                          ? permissions.mode
                          : null
                      }
                      disabled={chat.blocked}
                    />
                  </Fold>
                ) : null}
                {!phone && modeDecides ? (
                  <Fold name="permissions">
                    <PermissionModePicker
                      value={permissions.mode}
                      onChange={permissions.onChange}
                      disabled={locked || permissions.loading}
                    />
                  </Fold>
                ) : null}
                <span className="ml-auto flex shrink-0 items-center gap-1">
                  {workers.actions}
                  {sendButton}
                </span>
              </div>
            )}
          </div>
        </div>
      </div>
      {chat.showSuggestions && !state.blocked && !send.streaming ? (
        <StarterPrompts
          dormant={state.hasContent}
          onPick={(prompt) => {
            if (state.hasContent) return
            editorRef.current?.insertText(prompt)
            editorRef.current?.focus()
          }}
        />
      ) : null}
      <input
        ref={fileInputRef}
        type="file"
        multiple
        hidden
        onChange={(event) => {
          void state.attachFiles(Array.from(event.target.files ?? []))
          event.target.value = ''
        }}
      />
      {phone ? (
        <ChatSettingsSheet
          open={settingsOpen}
          onOpenChange={setSettingsOpen}
          model={models.selected}
          modelOptions={models.options}
          catalogLoading={models.loading}
          permissionMode={permissions.mode}
          permissionModeLoading={permissions.loading}
          showPermissionMode={modeDecides}
          thinkingLevel={models.thinkingLevel}
          speed={models.speed}
          onSpeedChange={models.onSpeedChange}
          showWorkingDir={folder.shown}
          workingDir={folder.value}
          showMemoryBank={options.memory.shown}
          memoryBank={options.memory.bank}
          defaultWorkingDir={folder.fallback}
          worktreePicker={folder.worktrees}
          disabled={locked}
          modelDisabled={
            models.locked || models.fixed !== undefined || !capabilities.model
          }
          onModelChange={models.onSelect}
          onMemoryBankChange={options.memory.onChange}
          onWorkingDirChange={folder.onChange}
          onThinkingLevelChange={models.onThinkingLevelChange}
          onPermissionModeChange={permissions.onChange}
          attachDisabled={state.blocked}
          controls={workers.controls}
          agentOptions={options.agent}
          running={send.streaming}
          agentOptionsDisabled={chat.blocked}
          onAttachFiles={
            capabilities.attachments
              ? () => {
                  // Inside the tap, so the browser lets the picker open.
                  fileInputRef.current?.click()
                  setSettingsOpen(false)
                }
              : undefined
          }
        />
      ) : null}
    </div>
  )
}
