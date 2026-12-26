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
import { PermissionButton } from '@/components/permissions/PermissionButton'
import { PermissionModePicker } from '@/components/permissions/PermissionModePicker'
import { PermissionNotePill } from '@/components/permissions/PermissionNotePill'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import {
  formatMegabytes,
  MAX_ATTACHMENT_BYTES,
} from '@/lib/attachments/from-files'
import { markComposerUsed } from '@/lib/composer-insert'
import { folderLockReason } from '@/lib/folder-row'
import { ALL_HARNESS_CAPABILITIES, DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import { useSendKey } from '@/lib/send-key'
import { cn } from '@/lib/utils'
import { AttachmentButton } from '../../AttachmentButton'
import { GENERIC_COMPOSER_PLACEHOLDER } from '../../agent-defaults'
import { AgentOptionsMenu } from '../../agent-options/AgentOptionsMenu'
import { BankPicker } from '../../BankPicker'
import { ChatSettingsSheet } from '../../ChatSettingsSheet'
import {
  ComposerFolderButton,
  focusProjectControl,
} from '../../ComposerFolderButton'
import { ComposerModelPicker } from '../../ComposerModelPicker'
import { composerCardClass } from '../../composer-chrome'
import { stageComposerHandoff } from '../../composer-handoff'
import { animateComposerHeight } from '../../composer-height'
import { DirectoryPicker, type FolderPickerProps } from '../../DirectoryPicker'
import { StarterPrompts } from '../../StarterPrompts'
import { useFileDrop } from '../../use-file-drop'
import { useModelChords } from '../../use-model-chords'
import type { ComposerHost } from '../host'
import { ComposerMenu, type ComposerMenuHandle } from './ComposerMenu'
import { DraftEditor, type DraftEditorHandle } from './DraftEditor'
import { SendButton } from './SendButton'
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
  const trayRef = useRef<HTMLDivElement>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [settingsPage, setSettingsPage] = useState<'settings' | 'permissions'>(
    'settings',
  )
  const openSettings = (page: 'settings' | 'permissions') => {
    setSettingsPage(page)
    setSettingsOpen(true)
  }

  const state = useDraftState(host, editorRef)
  // The menu and the height follow the editor on the page.
  const [editor, setEditor] =
    useState<ReturnType<DraftEditorHandle['editor']>>(null)
  useLayoutEffect(() => {
    if (editor && !editor.isDestroyed && slotRef.current) {
      return animateComposerHeight(slotRef.current, editor.view.dom)
    }
  }, [editor])

  const submit = () =>
    state.submit(() => {
      // The sent bubble forms out of where the words were.
      const rect = shellRef.current
        ?.querySelector('.composer-editor > :first-child')
        ?.getBoundingClientRect()
      stageComposerHandoff(rect && rect.width > 0 ? rect : null)
    })

  // The running turn keeps the options it started with.
  const locked = send.streaming || chat.blocked
  useModelChords(shellRef, models, {
    enabled: !(locked || models.locked || models.fixed),
    effort: capabilities.model && capabilities.effort,
  })
  const dragging = useFileDrop({
    anchorRef: shellRef,
    disabled: state.blocked,
    onFiles: (picked) => void state.attachFiles(picked),
  })

  const openFile = files.onOpenMention
  const chips = useMemo(
    () => ({ attachments: state.files, openFile }),
    [state.files, openFile],
  )
  const ownHarness =
    chat.harness && chat.harness !== DEFAULT_HARNESS_ID ? chat.harness : null
  const placeholder = chat.blocked
    ? (chat.blockedPlaceholder ?? 'chat unavailable…')
    : send.streaming
      ? send.queueWhileStreaming
        ? 'Queue a message…'
        : 'Generating a response…'
      : (chat.idlePlaceholder ?? GENERIC_COMPOSER_PLACEHOLDER)

  const { folder } = files
  const folderShown = folder.shown || folder.pending
  const tray = folderShown && folder.row
  // Gone from sight it stays mounted: a worker's control that is making a
  // worktree when the first message goes still moves the chat, or says why not.
  const hadTray = useRef(false)
  if (tray) hadTray.current = true
  const folderPicker: FolderPickerProps = {
    value: folder.value,
    onChange: folder.onChange,
    externalError: folder.error,
    defaultDir: folder.fallback,
    worktrees: folder.worktrees,
    noProject: folder.noProject,
  }
  const { request } = folder
  const handledRequest = useRef(request)
  // The row's picker and the button take the request themselves.
  useEffect(() => {
    if (!request || handledRequest.current === request) return
    handledRequest.current = request
    if (!tray) {
      if (!phone) return
      setSettingsPage('settings')
      setSettingsOpen(true)
    } else if (request.part === 'branch') {
      // After the palette has given the focus back.
      requestAnimationFrame(() => focusProjectControl(trayRef.current))
    }
  }, [request, tray, phone])

  const { permissions } = options
  const oneRow = phone && chat.compact === true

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
      disabled={!state.canSend}
      onSend={submit}
      onStop={send.stop}
    />
  )
  const settingsButton = (
    <Button
      variant="secondary"
      size={oneRow ? 'icon-touch' : 'icon-lg'}
      onPointerDown={keepCaret}
      onClick={() => openSettings('settings')}
      aria-label="attach files, model and settings"
    >
      <Plus aria-hidden />
    </Button>
  )
  // In both phone layouts: a message can be sent from either.
  const permissionButton =
    permissions.note || permissions.shown ? (
      <PermissionButton
        note={permissions.note}
        mode={permissions.loading ? null : permissions.mode}
        // A note is explained in the sheet; a mode is picked on its page.
        onOpen={() =>
          openSettings(permissions.note ? 'settings' : 'permissions')
        }
      />
    ) : null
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
      onFocusCapture={() => markComposerUsed(chat.composerId)}
      data-composer="rich"
      data-composer-streaming={send.streaming || undefined}
      data-composer-compact={oneRow || undefined}
      data-composer-welcome={chat.showSuggestions || undefined}
      // learn-iii-composer: tour anchor (workers/learn-iii). Do not remove.
      className="learn-iii-composer composer-shell relative"
    >
      {tray || (hadTray.current && folderShown) ? (
        <div
          ref={trayRef}
          className={
            tray
              ? 'composer-tray flex min-w-0 items-center gap-2 text-sm text-ink-faint'
              : 'hidden'
          }
        >
          <div className="flex min-w-0 flex-1 items-center gap-0.5">
            <DirectoryPicker
              {...folderPicker}
              color={folder.color}
              // Out of sight it takes no request, now or once it is back.
              disabled={locked || folder.pending || !tray}
              openRequest={request?.part === 'folder' ? request.seq : undefined}
              triggerAppearance="chip"
              popoverAlign="start"
              className="min-w-0 max-w-[55%] shrink-0"
            />
            <div data-project-controls="" className="contents">
              {workers.projectControls}
            </div>
            {tray && folder.error ? (
              <span
                role="status"
                title={folder.error}
                className="min-w-0 truncate text-warn"
              >
                {folder.error}
              </span>
            ) : null}
          </div>
          {tray ? models.harnessPicker : null}
        </div>
      ) : null}
      <div className="relative">
        <ComposerMenu
          ref={menuRef}
          editor={editor}
          frameRef={cardRef}
          harness={ownHarness}
          compact={capabilities.compact}
          commands={host.commands}
          search={files.search}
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
              Drop to attach, up to {formatMegabytes(MAX_ATTACHMENT_BYTES)} each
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
          {/* The editor keeps its place in both layouts, or it would start
              over when a phone is turned. */}
          <div className={oneRow ? 'flex items-end gap-1 p-1' : undefined}>
            {oneRow ? (
              <>
                {settingsButton}
                {permissionButton}
              </>
            ) : null}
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
                  <>
                    {settingsButton}
                    {permissionButton}
                  </>
                ) : capabilities.attachments ? (
                  <AttachmentButton
                    onAttach={state.attach}
                    disabled={state.blocked}
                  />
                ) : null}
                {folderShown && !phone ? (
                  <ComposerFolderButton
                    shown={folder.button && !tray}
                    inPane={folder.inPane}
                    picker={folderPicker}
                    color={folder.color}
                    controls={workers.projectControls}
                    lockReason={folderLockReason({
                      working: send.streaming,
                      blocked: chat.blocked,
                      loading: folder.pending,
                    })}
                    request={request}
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
                      disabled={chat.blocked}
                    />
                  </Fold>
                ) : null}
                {phone ? null : permissions.note ? (
                  <Fold name="permission-note">
                    <PermissionNotePill note={permissions.note} />
                  </Fold>
                ) : permissions.shown ? (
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
          openAt={settingsPage}
          onOpenChange={setSettingsOpen}
          model={models.selected}
          modelOptions={models.options}
          catalogLoading={models.loading}
          permissionMode={permissions.mode}
          permissionModeLoading={permissions.loading}
          showPermissionMode={permissions.shown}
          permissionNote={permissions.note}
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
          projectControls={workers.projectControls}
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
