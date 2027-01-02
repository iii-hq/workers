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
import { requestsRule } from '@/lib/backend/acp-options'
import { markComposerUsed } from '@/lib/composer-insert'
import { ALL_HARNESS_CAPABILITIES, DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import { formatMention } from '@/lib/mentions/token'
import { type SendTo, useSendKey } from '@/lib/send-key'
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
import { focusProjectControl } from '../../folder-request'
import { StarterPrompts } from '../../StarterPrompts'
import { mentionDroppedChat, useFileDrop } from '../../use-file-drop'
import { useModelChords } from '../../use-model-chords'
import { ComposerPlace } from '../ComposerPlace'
import type { ComposerHost } from '../host'
import {
  suggestionPlaceholder,
  UseSuggestion,
} from '../next-prompt/NextPromptHint'
import { useNextPromptKeys } from '../next-prompt/use-next-prompt-keys'
import { useSuggestionRoom } from '../next-prompt/use-suggestion-room'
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
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [settingsPage, setSettingsPage] = useState<'settings' | 'permissions'>(
    'settings',
  )
  const openSettings = (page: 'settings' | 'permissions') => {
    setSettingsPage(page)
    setSettingsOpen(true)
  }

  const state = useDraftState(host, editorRef, shellRef)
  // The menu and the height follow the editor on the page.
  const [editor, setEditor] =
    useState<ReturnType<DraftEditorHandle['editor']>>(null)
  useLayoutEffect(() => {
    if (editor && !editor.isDestroyed && slotRef.current) {
      return animateComposerHeight(slotRef.current, editor.view.dom)
    }
  }, [editor])

  // Whether the person wrote in this box, or the page alone put words there.
  const typedRef = useRef(false)
  useEffect(() => {
    const box = shellRef.current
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

  /** Enter and the button: the person's own hand. */
  const submit = (to: SendTo = 'here') =>
    state.submit(
      () => {
        // The sent bubble forms out of where the words were.
        const rect = shellRef.current
          ?.querySelector('.composer-editor > :first-child')
          ?.getBoundingClientRect()
        stageComposerHandoff(rect && rect.width > 0 ? rect : null)
      },
      to,
      (sent) => {
        send.onSentByHand?.({ ...sent, typed: typedRef.current })
        typedRef.current = false
      },
    )
  const background = send.submitInBackground
    ? { newChat: send.newChat === true, submit }
    : undefined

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
      mention: (provider, id) => state.mention(formatMention(provider, id)),
    }),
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

  const { suggestion } = chat
  const fillFromSuggestion = (prompt: string) => {
    if (state.hasContent) return
    // What was typed before is gone: these words are the page's.
    typedRef.current = false
    editorRef.current?.insertText(prompt)
    editorRef.current?.focus()
  }
  useNextPromptKeys(shellRef, suggestion, fillFromSuggestion)
  const suggestionRoom = useSuggestionRoom(suggestion, !state.hasContent)

  const { folder } = files
  const inFolder = folder.shown || folder.pending
  const tray = inFolder && folder.row !== false
  // Gone from sight it stays mounted: a worker's control that is making a
  // worktree when the first message goes still moves the chat, or says why not.
  const hadTray = useRef(false)
  if (tray) hadTray.current = true
  // A new chat has where it works, and what it may do, in a row under the box;
  // its headline has the folder. Both are gone from there once the first
  // message is on its way, and while a notice asks for another folder.
  const below = chat.showSuggestions && folder.row !== false
  const folderInHeadline = below && !folder.inRow
  const trayRef = useRef<HTMLDivElement>(null)
  const { request: folderRequest, openInHeadline } = folder
  const handledRequest = useRef(folderRequest)
  // The row's picker takes a request for the folder itself.
  useEffect(() => {
    if (!folderRequest || handledRequest.current === folderRequest) return
    handledRequest.current = folderRequest
    if (folderInHeadline && folderRequest.part === 'folder') openInHeadline?.()
    else if (tray && folderRequest.part === 'branch') {
      // After the palette has given the focus back.
      requestAnimationFrame(() => focusProjectControl(trayRef.current))
    }
  }, [folderRequest, tray, folderInHeadline, openInHeadline])
  const oneRow = phone && chat.compact === true

  const draftEditor = (
    <DraftEditor
      ref={editorRef}
      onEditor={setEditor}
      initialText={host.draft.initialText ?? ''}
      initialChips={host.draft.initialAttachments ?? []}
      placeholder={placeholder}
      {...(suggestion && suggestionPlaceholder(suggestion, fillFromSuggestion))}
      ariaLabel={chat.inputLabel ?? 'message composer'}
      disabled={state.blocked}
      autoFocus={chat.autoFocus && !state.blocked}
      chips={chips}
      keys={{
        sendKey,
        submit: () => submit(),
        background,
        menu: (event) => menuRef.current?.onKey(event) ?? false,
        history: state.history,
      }}
      onChange={(text, ids, places, hasMoved) => {
        // Emptied again: what comes next can be the page's.
        if (!text.trim()) typedRef.current = false
        state.onEditorChange(text, ids, places, hasMoved)
      }}
      onPaste={state.onPaste}
      onCopy={state.onCopy}
    />
  )
  const sendButton = (
    <SendButton
      chatId={chat.sessionId}
      streaming={send.streaming}
      stopping={send.stopping}
      hasContent={state.hasContent}
      // What can't go into the queue either leaves the button to Stop.
      queues={send.queueWhileStreaming && !send.submitBlocked}
      waits={state.waits}
      disabled={state.blocked || (send.submitBlocked && !send.holdSubmit)}
      onSend={() => submit()}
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
  const { note } = permissions
  // In both phone layouts: a message can be sent from either.
  const permissionButton =
    note || modeDecides ? (
      <PermissionButton
        note={note}
        mode={permissions.loading ? null : permissions.mode}
        loading={permissions.loading}
        named={below}
        // A note is explained in the sheet; a mode is picked on its page.
        onOpen={() => openSettings(note ? 'settings' : 'permissions')}
      />
    ) : null
  const permissionPicker = note ? (
    <PermissionNotePill note={note} />
  ) : modeDecides ? (
    <PermissionModePicker
      value={permissions.mode}
      onChange={permissions.onChange}
      disabled={locked}
      loading={permissions.loading}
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
      className="learn-iii-composer composer-shell relative flex flex-col"
    >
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
          data-suggestion-room={suggestionRoom || undefined}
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
          {/* The editor keeps its place in both layouts, or it would start
              over when a phone is turned. */}
          <div className={oneRow ? 'flex items-end gap-1 p-1' : undefined}>
            {oneRow ? settingsButton : null}
            {oneRow && !below ? permissionButton : null}
            <div
              ref={slotRef}
              className={cn('composer-editor-slot', oneRow && 'min-w-0 flex-1')}
            >
              {draftEditor}
              <UseSuggestion
                suggestion={suggestion}
                shown={!state.hasContent}
                accept={fillFromSuggestion}
              />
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
                {phone && !below ? permissionButton : null}
                {tray && !below ? null : models.harnessPicker}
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
                {/* It folds only here: the row under a new chat's box has
                    room. */}
                {!phone && !below && permissionPicker ? (
                  <Fold name={note ? 'permission-note' : 'permissions'}>
                    {permissionPicker}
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
      <ComposerPlace
        ref={trayRef}
        below={below}
        strip={tray}
        folderInRow={folder.inRow}
        picker={
          tray || (hadTray.current && inFolder) ? (
            <DirectoryPicker
              value={folder.value}
              color={folder.color}
              onChange={folder.onChange}
              locked={false}
              // Out of sight it takes no request, now or once it is back.
              disabled={locked || folder.pending || !tray || folderInHeadline}
              hidden={!tray || folderInHeadline}
              externalError={folder.error}
              openRequest={
                folderRequest?.part === 'folder' ? folderRequest.seq : undefined
              }
              defaultDir={folder.fallback}
              worktrees={folder.worktrees}
              noProject={folder.noProject}
              triggerAppearance="chip"
              popoverAlign="start"
              className="min-w-0 max-w-[55%] shrink-0"
            />
          ) : null
        }
        controls={workers.projectControls}
        worktree={folder.worktree}
        locked={locked || folder.pending}
        error={folder.error}
        permissions={phone ? permissionButton : permissionPicker}
      >
        {models.harnessPicker}
      </ComposerPlace>
      {chat.showSuggestions && !state.blocked && !send.streaming ? (
        chat.renderSuggestions ? (
          chat.renderSuggestions({
            dormant: state.hasContent,
            fill: fillFromSuggestion,
          })
        ) : (
          <StarterPrompts
            dormant={state.hasContent}
            onPick={fillFromSuggestion}
          />
        )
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
          showPermissionMode={modeDecides}
          permissionNote={note}
          thinkingLevel={models.thinkingLevel}
          speed={models.speed}
          onSpeedChange={models.onSpeedChange}
          showMemoryBank={options.memory.shown}
          memoryBank={options.memory.bank}
          disabled={locked}
          modelDisabled={
            models.locked || models.fixed !== undefined || !capabilities.model
          }
          onModelChange={models.onSelect}
          onMemoryBankChange={options.memory.onChange}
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
          onStartInBackground={
            background?.newChat && state.hasContent
              ? () => {
                  setSettingsOpen(false)
                  background.submit('new')
                }
              : undefined
          }
        />
      ) : null}
    </div>
  )
}
