import { Plus, TriangleAlert, X } from '@iii-workers/icons'
import { Selection } from '@tiptap/pm/state'
import {
  type MouseEvent,
  type ReactNode,
  useCallback,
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
import { isInBar, OWN_BUTTON, useMessageBar } from '@/lib/message-bar'
import { useSendKey } from '@/lib/send-key'
import { cn } from '@/lib/utils'
import { AttachmentButton } from '../../AttachmentButton'
import { GENERIC_COMPOSER_PLACEHOLDER } from '../../agent-defaults'
import {
  AgentOptionsMenu,
  agentModeStandsOut,
} from '../../agent-options/AgentOptionsMenu'
import { BankPicker } from '../../BankPicker'
import {
  ChatSettingsSheet,
  type ChatSettingsStart,
} from '../../ChatSettingsSheet'
import { ComposerModelPicker } from '../../ComposerModelPicker'
import { composerCardClass } from '../../composer-chrome'
import { stageComposerHandoff } from '../../composer-handoff'
import { animateComposerHeight } from '../../composer-height'
import { DirectoryPicker } from '../../DirectoryPicker'
import { focusProjectControl } from '../../folder-request'
import { StarterPrompts } from '../../StarterPrompts'
import { mentionDroppedChat, useFileDrop } from '../../use-file-drop'
import { useModelChords } from '../../use-model-chords'
import type { ComposerHost } from '../host'
import { MicOrSend } from '../MicOrSend'
import {
  openQuietControl,
  QuietControlsContext,
  useQuietControls,
} from '../quiet-controls'
import { usePhoneFold } from '../use-phone-fold'
import { useRowFocus } from '../use-row-focus'
import { ComposerMenu, type ComposerMenuHandle } from './ComposerMenu'
import { DraftEditor, type DraftEditorHandle } from './DraftEditor'
import { SendButton } from './SendButton'
import { useDraftState } from './use-draft-state'
import '../../conversation-design.css'

/** A control that folds to its icon in a narrow pane (`.composer-fold`). */
function Fold({
  name,
  quiet,
  hidden,
  children,
}: {
  name: string
  /** At its default: its icon says enough, however wide the pane is. */
  quiet?: boolean
  hidden?: boolean
  children: ReactNode
}) {
  return (
    <span
      className={cn(
        'composer-fold shrink-0 items-center gap-1',
        hidden ? 'hidden' : 'flex',
      )}
      data-fold={name}
      data-quiet={quiet || undefined}
    >
      {children}
    </span>
  )
}

/**
 * A finger on a button must not take the caret: that drops the keyboard and
 * moves the button away. A press in something the button opened, which React
 * hands up here too, is that thing's own.
 *
 * On the mouse event a browser makes of a tap: that one moves the focus, and
 * stopping it never costs the tap its click.
 */
function keepCaret(event: MouseEvent<HTMLElement>): void {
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
  const [settingsPage, setSettingsPage] =
    useState<ChatSettingsStart>('settings')
  const openSettings = useCallback((page: ChatSettingsStart) => {
    setSettingsPage(page)
    setSettingsOpen(true)
  }, [])
  // The narrowest panes and a phone's one line have the model in the settings
  // sheet only: a request to open it opens that.
  const { openRequest } = models
  const answered = useRef(openRequest)
  useEffect(() => {
    if (answered.current === openRequest) return
    answered.current = openRequest
    const picker = shellRef.current?.querySelector('.composer-mobile-model')
    if (picker ? getComputedStyle(picker).display === 'none' : phone) {
      openSettings('settings')
    }
  }, [openRequest, openSettings, phone])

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

  // An agent with rules of its own about requests shows those instead.
  const { permissions } = options
  const modeDecides =
    permissions.shown && !(options.agent && requestsRule(options.agent.view))
  // The running turn keeps the options it started with.
  const locked = send.streaming || chat.blocked
  useModelChords(shellRef, models, {
    enabled: !(
      locked ||
      models.locked ||
      models.switching ||
      models.fixed ||
      models.lockedReason
    ),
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
  const inFolder = folder.shown || folder.pending
  const tray = inFolder && folder.row
  // Gone from sight it stays mounted: a worker's control that is making a
  // worktree when the first message goes still moves the chat, or says why not.
  const hadTray = useRef(false)
  if (tray) hadTray.current = true
  const trayRef = useRef<HTMLDivElement>(null)
  const { request: folderRequest } = folder
  const handledRequest = useRef(folderRequest)
  // The row's picker takes a request for the folder itself.
  useEffect(() => {
    if (!folderRequest || handledRequest.current === folderRequest) return
    handledRequest.current = folderRequest
    if (tray && folderRequest.part === 'branch') {
      // After the palette has given the focus back.
      requestAnimationFrame(() => focusProjectControl(trayRef.current))
    }
  }, [folderRequest, tray])

  const { menu } = options
  const quiet = useQuietControls(chat.sessionId)
  const bar = useMessageBar()
  // A desktop's "+" lists at least the files and the commands.
  const menuShown = !state.blocked || menu.shown || quiet.list.length > 0
  const showQuietControl = (id: string) => {
    quiet.keep(id)
    // After the menu has given the focus back.
    requestAnimationFrame(() => openQuietControl(shellRef.current, id))
  }
  const handledOpen = useRef(menu.openRequest)
  useEffect(() => {
    if (handledOpen.current === menu.openRequest) return
    handledOpen.current = menu.openRequest
    openSettings('settings')
  }, [menu.openRequest, openSettings])
  // Gone while it was open, the menu doesn't come back open.
  useEffect(() => {
    if (!phone && !menuShown) setSettingsOpen(false)
  }, [phone, menuShown])

  const [agentName, setAgentName] = useState<string | null>(null)
  const [agentPage, setAgentPage] = useState<HTMLElement | null>(null)
  const agentPicker = options.agentPicker?.({
    inBar: isInBar(bar, OWN_BUTTON.agent),
    page: agentPage,
    onName: setAgentName,
    onDone: () => setSettingsOpen(false),
  })

  const { memory } = options
  // Anything but iii asking first is said in words, and on the folded line.
  const permissionsStandOut =
    Boolean(permissions.note) ||
    (modeDecides && !permissions.loading && permissions.mode !== 'manual')
  // Emptied, a message of the queue is removed with Send.
  const writes = state.hasContent || state.editsQueued
  const { folded } = usePhoneFold(shellRef, {
    enabled: phone && !chat.compact && !chat.showSuggestions,
    held: writes || state.notice !== null,
  })
  // A side chat's one row on a phone keeps the place for Send; "+" dictates.
  const sideRow = phone && chat.compact === true
  const oneRow = sideRow || folded
  const sends = writes || sideRow
  useRowFocus(shellRef)
  const listsMore = menuShown || agentName !== null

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
      // Emptied, a message of the queue is removed with it.
      hasContent={state.hasContent || state.editsQueued}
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
      onMouseDown={keepCaret}
      onClick={() => openSettings('settings')}
      aria-label="attach files, model and settings"
    >
      <Plus aria-hidden />
    </Button>
  )
  const { note, mode, loading } = permissions
  // In both phone layouts: a message can be sent from either.
  const permissionButton =
    note || modeDecides ? (
      <PermissionButton
        note={note}
        mode={loading ? null : mode}
        // A note is explained in the sheet; a mode is picked on its page.
        onOpen={() => openSettings(note ? 'settings' : 'permissions')}
      />
    ) : null
  const permissionControl = note ? (
    <Fold name="permission-note">
      <PermissionNotePill note={note} />
    </Fold>
  ) : modeDecides ? (
    <Fold name="permissions" quiet={!permissionsStandOut}>
      <PermissionModePicker
        value={mode}
        onChange={permissions.onChange}
        disabled={locked}
        loading={loading}
      />
    </Fold>
  ) : null
  // Taken out of the box they are behind "+", and here only while they say
  // something: anything but iii asking first is never out of sight.
  const permissionsInBar =
    isInBar(bar, OWN_BUTTON.permissions) || permissionsStandOut
  const modeInBar =
    isInBar(bar, OWN_BUTTON.mode) ||
    (options.agent ? agentModeStandsOut(options.agent.view) : false)
  // With harnesses to look at, the picker opens during a turn too, and says why
  // nothing can be changed.
  const modelPaused =
    send.streaming && !chat.blocked && models.harnesses
      ? 'Wait for the current turn to finish.'
      : null
  const modelPicker = (
    <ComposerModelPicker
      {...models}
      harness={chat.harness}
      capabilities={capabilities}
      disabled={locked && !modelPaused}
      pausedReason={modelPaused}
      layout={phone ? 'narrow' : 'wide'}
    />
  )

  // Behind the phone's "+", or the desktop's "Chat options".
  const settings = (
    <ChatSettingsSheet
      presentation={phone ? 'sheet' : 'menu'}
      open={settingsOpen}
      openAt={settingsPage}
      // Its own button opens the list, wherever the palette led to before.
      onOpenChange={(open) =>
        open ? openSettings('settings') : setSettingsOpen(false)
      }
      model={models.selected}
      modelOptions={models.options}
      harness={chat.harness}
      harnessChoice={models.harnesses}
      modelLockedReason={models.lockedReason ?? modelPaused}
      modelSwitching={models.switching}
      modelProviders={models.providers}
      showReasoningEffort={capabilities.effort}
      modelOptionChoices={models.modelOptions}
      onModelOptionsChange={models.onModelOptionsChange}
      modelOptionsError={models.optionsError}
      catalogLoading={models.loading}
      permissionMode={permissions.mode}
      permissionModeLoading={permissions.loading}
      // A desktop has a button for these beside the menu, unless it was taken
      // out.
      showPermissionMode={modeDecides && (phone || !permissionsInBar)}
      permissionNote={phone ? permissions.note : null}
      thinkingLevel={models.thinkingLevel}
      speed={models.speed}
      onSpeedChange={models.onSpeedChange}
      showMemoryBank={memory.shown}
      memoryBank={memory.bank}
      disabled={locked}
      offReason={
        // The agent alone is never off.
        !(phone || memory.shown)
          ? undefined
          : send.streaming
            ? "What's off can't be changed while the agent works."
            : chat.blocked
              ? "What's off can't be changed until the harness runs."
              : undefined
      }
      showModel={phone && (capabilities.model || Boolean(models.harnesses))}
      modelDisabled={models.locked || models.fixed !== undefined}
      onModelChange={models.onSelect}
      onMemoryBankChange={memory.onChange}
      onThinkingLevelChange={models.onThinkingLevelChange}
      onPermissionModeChange={permissions.onChange}
      quietControls={phone ? undefined : quiet.list}
      onQuietControl={showQuietControl}
      attachDisabled={state.blocked}
      // On a desktop these stay in the toolbar: they hold state, so once.
      controls={phone ? workers.controls : undefined}
      agent={
        agentPicker && agentName !== null
          ? { name: agentName, pageRef: setAgentPage }
          : undefined
      }
      // Where Send has the microphone's place, or there is none.
      onDictate={
        workers.dictate && (sends || workers.dictate.installs) && !state.blocked
          ? () => {
              // It writes where the caret is.
              editorRef.current?.focus()
              workers.dictate?.run()
            }
          : undefined
      }
      dictateInstalls={workers.dictate?.installs}
      onCommands={
        state.blocked
          ? undefined
          : () => {
              // Focus first: the menu follows the caret.
              editorRef.current?.focus()
              const view = editorRef.current?.editor()?.view
              if (!view) return
              // Behind what is selected, not in its place.
              const { tr, doc, selection } = view.state
              const end = doc.resolve(selection.to)
              // Words only: a selected divider would be replaced.
              const caret =
                Selection.findFrom(end, 1, true) ??
                Selection.findFrom(end, -1, true)
              if (!caret) return
              const before = caret.$to.nodeBefore
              const joins = before && !/\s$/.test(before.text ?? '')
              view.dispatch(
                tr.setSelection(caret).insertText(joins ? ' /' : '/'),
              )
            }
      }
      agentOptions={phone || !modeInBar ? options.agent : null}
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
      editsBar={menu.shown}
    />
  )

  // A right click on the row: which buttons stand there. Not on what one of
  // them opened, which React hands up here too.
  const editBar = (event: MouseEvent<HTMLElement>) => {
    if (phone || !menu.shown) return
    if (!event.currentTarget.contains(event.target as Node)) return
    event.preventDefault()
    openSettings('bar')
  }

  return (
    <div
      ref={shellRef}
      onFocusCapture={() => markComposerUsed(chat.composerId)}
      data-composer="rich"
      data-composer-streaming={send.streaming || undefined}
      data-composer-compact={oneRow || undefined}
      data-composer-folded={folded || undefined}
      data-composer-welcome={chat.showSuggestions || undefined}
      // learn-iii-composer: tour anchor (workers/learn-iii). Do not remove.
      className="learn-iii-composer composer-shell relative"
    >
      {tray || (hadTray.current && inFolder) ? (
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
              value={folder.value}
              color={folder.color}
              onChange={folder.onChange}
              locked={false}
              // Out of sight it takes no request, now or once it is back.
              disabled={locked || folder.pending || !tray}
              hidden={!tray}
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
          {/* One line on a phone while nobody writes, else the text with its
              row below. Both are the same elements in the same places: a field
              or a microphone that is built anew loses its text or its
              recording. */}
          <div className={oneRow ? 'composer-one-line' : undefined}>
            <div ref={slotRef} className="composer-editor-slot">
              {draftEditor}
            </div>
            {/* biome-ignore lint/a11y/noStaticElementInteractions: only keeps the caret in the text; its buttons are the controls */}
            <div
              className={cn(
                'flex min-w-0 items-center gap-1 px-2 pb-2',
                // The desktop's controls fold to icons as the pane narrows.
                phone ? 'composer-mobile-toolbar' : 'composer-desktop-toolbar',
              )}
              onMouseDown={phone ? keepCaret : undefined}
              // The desktop's own menu stays for the words above.
              onContextMenu={editBar}
            >
              {phone ? settingsButton : null}
              {!phone && !listsMore && capabilities.attachments ? (
                <AttachmentButton
                  onAttach={state.attach}
                  disabled={state.blocked}
                />
              ) : null}
              {!phone && listsMore ? settings : null}
              {/* What this chat has changed, by name. */}
              {!phone && workers.controls ? (
                <QuietControlsContext.Provider value={quiet}>
                  <Fold name="controls">{workers.controls}</Fold>
                </QuietControlsContext.Provider>
              ) : null}
              {agentPicker ? (
                <Fold name="agent" hidden={oneRow}>
                  {agentPicker}
                </Fold>
              ) : null}
              {!phone &&
              memory.shown &&
              (memory.bank !== null || isInBar(bar, OWN_BUTTON.memory)) ? (
                <Fold name="memory">
                  <BankPicker
                    value={memory.bank}
                    onChange={(next) => {
                      memory.onChange(next)
                      // This button goes with its bank: on to the options,
                      // which list the memory too.
                      if (next === null && !isInBar(bar, OWN_BUTTON.memory))
                        requestAnimationFrame(() =>
                          shellRef.current
                            ?.querySelector<HTMLElement>(
                              '[data-chat-options-trigger]',
                            )
                            ?.focus(),
                        )
                    }}
                    disabled={locked}
                  />
                </Fold>
              ) : null}
              {!phone && options.agent && modeInBar ? (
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
              {phone ? null : <span aria-hidden className="min-w-0 flex-1" />}
              {oneRow ? null : modelPicker}
              {!permissionsInBar || (folded && !permissionsStandOut)
                ? null
                : phone
                  ? permissionButton
                  : permissionControl}
              {phone && !oneRow ? (
                <span aria-hidden className="min-w-0 flex-1" />
              ) : null}
              <MicOrSend
                sends={sends}
                stops={send.streaming}
                actions={workers.actions}
              >
                {sendButton}
              </MicOrSend>
            </div>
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
      {phone ? settings : null}
    </div>
  )
}
