import {
  Bot,
  Brain,
  Paperclip,
  Shield,
  SlidersHorizontal,
  Sparkles,
} from '@iii-workers/icons'
import {
  type ReactNode,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { FullModeConfirmContent } from '@/components/permissions/FullModeConfirmDialog'
import { PERMISSION_MODE_ICONS } from '@/components/permissions/PermissionButton'
import { PermissionModePickerPanel } from '@/components/permissions/PermissionModePicker'
import {
  openPermissionNote,
  PermissionNoteIcon,
} from '@/components/permissions/PermissionNotePill'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import {
  SheetDensityContext,
  SheetMenuGroup,
  SheetMenuRow,
  SheetPage,
  useSheetNavigation,
} from '@/components/ui/SheetNavigation'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import type { PermissionNote } from '@/lib/chat-permissions'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { accountOf } from '@/lib/provider-accounts'
import { cn } from '@/lib/utils'
import { useUnsavedGuard } from '@/pages/Configuration/tabs/WorkersTab/useUnsavedGuard'
import type {
  ModelId,
  ModelOption,
  SpeedLevel,
  ThinkingLevel,
} from '@/types/chat'
import { AddProviderPanel } from './AddProviderPanel'
import { agentOptionsLabel } from './agent-options/AgentOptionsMenu'
import { AgentOptionsPanel } from './agent-options/AgentOptionsPanel'
import type { AgentOptionsHandle } from './agent-options/use-agent-options'
import { BankPickerPanel } from './BankPicker'
import { ChatOptionsMenu } from './ChatOptionsMenu'
import {
  DirectoryPicker,
  type FolderPickerProps,
  type WorktreePickerOptions,
} from './DirectoryPicker'
import { ModelIdentityMeta } from './ModelIdentity'
import { ModelPickerPanel } from './ModelPicker'
import {
  formatProviderLabel,
  getModelPresentation,
  providerForModel,
} from './model-picker-presentation'
import { ProviderConfigurationPanel } from './ProviderConfigurationPanel'

type ChatSettingsPage =
  | 'settings'
  | 'model'
  | 'provider-config'
  | 'add-provider'
  | 'permissions'
  | 'full-permissions'
  | 'agent'
  | 'memory'
  | 'agent-options'
  | 'directory'

/** How long a worker's control may take to draw what the caret is meant for. */
const TARGET_COMES_MS = 2000

/** Where the settings open: the list, one choice, or the list at the branch. */
export type ChatSettingsStart =
  | 'settings'
  | 'permissions'
  | 'directory'
  | 'branch'

interface ChatSettingsSheetProps {
  open: boolean
  /**
   * A phone's sheet, opened by the composer, or a desktop's menu behind its
   * own "Chat options" button. The list and its pages are the same.
   */
  presentation?: 'sheet' | 'menu'
  /** The menu's button is gone with its last entry; what it holds may stay. */
  hidden?: boolean
  /** Opened for one choice, it closes once that is made. */
  openAt?: ChatSettingsStart
  onOpenChange: (open: boolean) => void
  model: ModelId | null
  modelOptions: ModelOption[]
  catalogLoading?: boolean
  permissionMode: PermissionMode
  permissionModeLoading?: boolean
  showPermissionMode?: boolean
  /** Shown in place of the mode in a chat it does not decide. */
  permissionNote?: PermissionNote | null
  thinkingLevel: ThinkingLevel
  /** The chat's chosen speed; see `ModelPickerProps.speed`. */
  speed?: SpeedLevel
  onSpeedChange?: (next: SpeedLevel) => void
  showWorkingDir?: boolean
  workingDir?: string | null
  showMemoryBank?: boolean
  memoryBank?: string | null
  workingDirLocked?: boolean
  workingDirError?: string | null
  defaultWorkingDir?: string | null
  worktreePicker?: WorktreePickerOptions
  workingDirNoProject?: FolderPickerProps['noProject']
  disabled?: boolean
  /** Why some of it is off right now. */
  offReason?: string
  /** False in a chat whose harness takes no model. */
  showModel?: boolean
  /** Disable only model/reasoning while leaving other chat settings usable. */
  modelDisabled?: boolean
  onModelChange: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  onMemoryBankChange?: (next: string | null) => void
  onWorkingDirChange?: (next: string) => void
  onThinkingLevelChange: (next: ThinkingLevel) => void
  onPermissionModeChange: (next: PermissionMode) => void
  /** A phone composer has no attach button of its own: it lives here. */
  onAttachFiles?: () => void
  /** Attaching follows the editor, not the turn options: a queued message
 can still take files mid-stream. Defaults to `disabled`. */
  attachDisabled?: boolean
  /**
   * A worker's per-session controls (the judge picker): on a phone they
   * live here, under the model, instead of on the one-row toolbar.
   */
  controls?: ReactNode
  /** A worker's controls that belong to the folder (its branch). */
  projectControls?: ReactNode
  /** The chat's agent profile; its picker draws the page into `pageRef`. */
  agent?: { name: string; pageRef: (page: HTMLElement | null) => void }
  /** An ACP agent's mode and other options for this chat; null hides them. */
  agentOptions?: AgentOptionsHandle | null
  /** A turn runs: an option changed now reaches the agent with the next message. */
  running?: boolean
  /** Options follow the composer, not the turn: usable while a turn runs. */
  agentOptionsDisabled?: boolean
}

interface SettingsSectionProps {
  id: string
  label: string
  children: ReactNode
  className?: string
}

function SettingsSection({
  id,
  label,
  children,
  className,
}: SettingsSectionProps) {
  const menu = useContext(SheetDensityContext) === 'menu'
  return (
    <section
      aria-labelledby={id}
      className={cn(menu && 'not-first:border-t border-edge p-1', className)}
    >
      <h3
        id={id}
        className={
          menu
            ? 'sr-only'
            : 'mb-2 px-1 font-sans text-meta font-medium text-ink-ghost'
        }
      >
        {label}
      </h3>
      <SheetMenuGroup>{children}</SheetMenuGroup>
    </section>
  )
}

function directoryName(path: string | null | undefined): string {
  if (!path) return 'Choose directory'
  return path.split('/').filter(Boolean).at(-1) ?? path
}

/**
 * The chat's settings as one sheet on a phone and one menu on a desktop, with
 * an in-place navigation stack.
 * Every drill-in selector replaces the current page instead of opening a
 * competing portal, so pointer events and focus stay owned by one sheet.
 */
export function ChatSettingsSheet({
  open,
  presentation = 'sheet',
  hidden = false,
  openAt = 'settings',
  onOpenChange,
  model,
  modelOptions,
  catalogLoading,
  permissionMode,
  permissionModeLoading,
  showPermissionMode = true,
  permissionNote,
  thinkingLevel,
  speed,
  onSpeedChange,
  showWorkingDir,
  workingDir,
  showMemoryBank,
  memoryBank,
  workingDirLocked,
  workingDirError,
  defaultWorkingDir,
  worktreePicker,
  workingDirNoProject,
  disabled,
  offReason,
  showModel = true,
  modelDisabled,
  onModelChange,
  onMemoryBankChange,
  onWorkingDirChange,
  onThinkingLevelChange,
  onPermissionModeChange,
  onAttachFiles,
  attachDisabled,
  controls,
  projectControls,
  agent,
  agentOptions,
  running = false,
  agentOptionsDisabled,
}: ChatSettingsSheetProps) {
  const navigation = useSheetNavigation<ChatSettingsPage>('settings')
  const { push, reset } = navigation
  useLayoutEffect(() => {
    if (open && (openAt === 'permissions' || openAt === 'directory'))
      push(openAt)
    else reset()
  }, [open, openAt, push, reset])
  // A choice that is gone meanwhile leaves the list, not an empty page.
  const gone =
    (navigation.page === 'agent' && !agent) ||
    (navigation.page === 'model' && !showModel) ||
    (navigation.page.endsWith('permissions') && !showPermissionMode) ||
    (navigation.page === 'memory' && !showMemoryBank) ||
    (navigation.page === 'directory' && !showWorkingDir)
  const page = gone ? 'settings' : navigation.page
  const contentRef = useRef<HTMLDivElement>(null)
  const branchDone = useRef(false)
  /** What the caret goes to, where it was opened for one choice. */
  const target =
    openAt === 'directory' && page === 'directory'
      ? 'input'
      : openAt === 'branch' && page === 'settings'
        ? '[data-project-controls] button'
        : null
  useEffect(() => {
    if (!open) branchDone.current = false
    // Back in the list from another choice, the branch isn't asked for again.
    if (!open || !target || branchDone.current) return
    const until = performance.now() + TARGET_COMES_MS
    let frame = 0
    const take = () => {
      const content = contentRef.current
      const found = content?.querySelector<HTMLElement>(target)
      const dialog = document.activeElement?.closest('[role="dialog"]')
      branchDone.current = openAt === 'branch'
      // A worker's control can still be drawing itself, and another dialog
      // keeps the focus it has.
      if (found && (!dialog || dialog.contains(content))) found.focus()
      else if (performance.now() < until) frame = requestAnimationFrame(take)
    }
    // Whoever goes on by hand meanwhile keeps the place they went to.
    const stop = () => cancelAnimationFrame(frame)
    // After the palette has given the focus back.
    frame = requestAnimationFrame(take)
    document.addEventListener('keydown', stop, true)
    document.addEventListener('pointerdown', stop, true)
    return () => {
      stop()
      document.removeEventListener('keydown', stop, true)
      document.removeEventListener('pointerdown', stop, true)
    }
  }, [open, openAt, target])
  const [configurationProvider, setConfigurationProvider] = useState<
    string | null
  >(null)
  const configurationGuard = useUnsavedGuard()
  const providers = useConversationsCtxOptional()?.presentProviders ?? []
  const accounts = useModelAccounts(providers)
  const modelPresentation = getModelPresentation(model, modelOptions, providers)
  const modelProviderId = providerForModel(model ?? undefined)
  const openProviderConfiguration = (providerId: string) => {
    setConfigurationProvider(providerId)
    navigation.push('provider-config')
  }

  function handleOpenChange(next: boolean) {
    if (next) {
      onOpenChange(true)
      return
    }
    configurationGuard.tryNavigate(() => {
      setConfigurationProvider(null)
      onOpenChange(false)
    })
  }
  // Opened for this choice alone: done with it.
  const leave = () => {
    if (page === openAt) handleOpenChange(false)
    else navigation.back()
  }
  const menu = presentation === 'menu'
  const listsFolder = Boolean(showWorkingDir && onWorkingDirChange)
  // Once a worker's control was here it stays, whatever page is shown, after
  // this closes, and when the folder leaves the list because the Context pane
  // has it: one that is making a worktree still moves the chat.
  const hadControls = useRef(false)
  if (open && listsFolder && projectControls) hadControls.current = true
  const keeps = hadControls.current && Boolean(projectControls)
  const ModeIcon = permissionModeLoading
    ? Shield
    : PERMISSION_MODE_ICONS[permissionMode]
  const backLabel = menu ? 'Back to chat options' : 'Back to chat settings'

  const list = (
    <>
      {onAttachFiles ? (
        <SettingsSection id="chat-settings-files" label="Files">
          <SheetMenuRow
            label="Attach files"
            icon={<Paperclip className="size-4.5" aria-hidden />}
            disabled={attachDisabled ?? disabled}
            onClick={onAttachFiles}
          />
        </SettingsSection>
      ) : null}
      {showModel ? (
        <SettingsSection id="chat-settings-model" label="Model">
          <SheetMenuRow
            label={modelPresentation.label}
            value={
              modelPresentation.provider ? (
                <span className="inline-flex items-center gap-1.5">
                  <ModelIdentityMeta
                    providerId={modelProviderId}
                    providerLabel={modelPresentation.provider}
                    provider={providers.find((p) => p.id === modelProviderId)}
                    account={accountOf(accounts, modelProviderId)}
                  />
                  {!catalogLoading && modelPresentation.unavailable ? (
                    <span className="text-warn">Unavailable</span>
                  ) : null}
                </span>
              ) : undefined
            }
            icon={<Sparkles className="size-4.5" aria-hidden />}
            disabled={disabled || modelDisabled || catalogLoading}
            onClick={() => navigation.push('model')}
          />
        </SettingsSection>
      ) : null}
      {controls ? (
        <SettingsSection id="chat-settings-session" label="Session">
          <div className="flex flex-wrap items-center gap-2 px-1 py-1">
            {controls}
          </div>
        </SettingsSection>
      ) : null}

      {showPermissionMode ||
      permissionNote ||
      agent ||
      (showMemoryBank && onMemoryBankChange) ||
      agentOptions ? (
        <SettingsSection id="chat-settings-behavior" label="Behavior">
          {permissionNote ? (
            <SheetMenuRow
              label={
                <span className="block py-2.5">
                  Permissions
                  <span className="block font-normal text-ink-faint">
                    {permissionNote.label}
                  </span>
                  <span className="block text-sm font-normal text-ink-faint">
                    {permissionNote.description}
                  </span>
                </span>
              }
              icon={
                <PermissionNoteIcon
                  note={permissionNote}
                  className="size-4.5"
                />
              }
              onClick={() => {
                handleOpenChange(false)
                openPermissionNote(permissionNote)
              }}
            />
          ) : showPermissionMode ? (
            <SheetMenuRow
              label="Permissions"
              value={
                <span className="capitalize">
                  {permissionModeLoading ? 'Loading' : permissionMode}
                </span>
              }
              icon={<ModeIcon className="size-4.5" aria-hidden />}
              disabled={disabled || permissionModeLoading}
              onClick={() => navigation.push('permissions')}
            />
          ) : null}
          {agent ? (
            <SheetMenuRow
              label="Agent"
              value={agent.name}
              icon={<Bot className="size-4.5" aria-hidden />}
              onClick={() => navigation.push('agent')}
            />
          ) : null}
          {showMemoryBank && onMemoryBankChange ? (
            <SheetMenuRow
              label="Memory"
              value={memoryBank ?? 'Auto'}
              icon={<Brain className="size-4.5" aria-hidden />}
              disabled={disabled}
              onClick={() => navigation.push('memory')}
            />
          ) : null}
          {agentOptions ? (
            <SheetMenuRow
              label="Mode"
              value={agentOptionsLabel(agentOptions.view)}
              icon={<SlidersHorizontal className="size-4.5" aria-hidden />}
              disabled={agentOptionsDisabled}
              onClick={() => {
                agentOptions.refresh()
                navigation.push('agent-options')
              }}
            />
          ) : null}
        </SettingsSection>
      ) : null}

      {listsFolder || keeps ? (
        <div className={listsFolder ? 'contents' : 'hidden'}>
          <SettingsSection id="chat-settings-environment" label="Environment">
            <SheetMenuRow
              label="Working directory"
              value={
                workingDirNoProject?.selected
                  ? 'No project'
                  : directoryName(workingDir)
              }
              icon={<FolderGlyph className="size-4.5" />}
              disabled={disabled || workingDirLocked}
              onClick={() => navigation.push('directory')}
            />
            {projectControls ? (
              <div
                data-project-controls=""
                className="flex min-w-0 flex-wrap items-center gap-2 px-3 py-1 has-[>[data-iii-ui]:only-child:empty]:hidden"
              >
                {projectControls}
              </div>
            ) : null}
          </SettingsSection>
        </div>
      ) : null}
    </>
  )
  const pages = (
    <>
      {page === 'model' ? (
        <SheetPage
          title="Model & reasoning"
          description="Choose the model, its reasoning effort and speed."
          onBack={navigation.back}
          backLabel={backLabel}
          contentClassName="flex overflow-hidden"
        >
          <ModelPickerPanel
            value={model}
            unavailableValue={
              !catalogLoading && modelPresentation.unavailable ? model : null
            }
            options={modelOptions}
            thinkingLevel={thinkingLevel}
            onChange={(next, effort) => {
              const result = onModelChange(next, effort)
              if (result instanceof Promise) onOpenChange(false)
              return result
            }}
            onThinkingLevelChange={onThinkingLevelChange}
            speed={speed}
            onSpeedChange={onSpeedChange}
            onConfigureProvider={openProviderConfiguration}
            onAddProvider={() => navigation.push('add-provider')}
            disabled={disabled || modelDisabled}
            loading={catalogLoading}
          />
        </SheetPage>
      ) : null}

      {page === 'add-provider' ? (
        <SheetPage
          title="Add a provider"
          description="Provider workers from the workers registry."
          onBack={navigation.back}
          backLabel="Back to models"
          contentClassName="flex overflow-hidden"
        >
          <AddProviderPanel
            disabled={disabled || modelDisabled}
            onConfigureProvider={openProviderConfiguration}
          />
        </SheetPage>
      ) : null}

      {page === 'provider-config' && configurationProvider ? (
        <SheetPage
          title={
            formatProviderLabel(configurationProvider) ?? configurationProvider
          }
          description="Credentials and provider-specific settings."
          onBack={() =>
            configurationGuard.tryNavigate(() => {
              navigation.back()
              setConfigurationProvider(null)
            })
          }
          backLabel="Back to models"
          contentClassName="overflow-hidden"
        >
          <ProviderConfigurationPanel
            providerId={configurationProvider}
            onDirtyChange={configurationGuard.setDirty}
          />
        </SheetPage>
      ) : null}

      {page === 'permissions' ? (
        <SheetPage
          title="Permissions"
          description="Control when functions require your approval."
          onBack={navigation.back}
          backLabel={backLabel}
          contentClassName="px-4 pb-4"
        >
          <PermissionModePickerPanel
            value={permissionModeLoading ? null : permissionMode}
            disabled={disabled || permissionModeLoading}
            // Opened for this choice alone: the one that holds will do.
            onReselect={
              openAt === 'permissions'
                ? () => handleOpenChange(false)
                : undefined
            }
            onRequestFull={() => navigation.push('full-permissions')}
            onChange={(next) => {
              onPermissionModeChange(next)
              leave()
            }}
          />
        </SheetPage>
      ) : null}

      {page === 'full-permissions' ? (
        <SheetPage
          title="Enable full permissions?"
          onBack={navigation.back}
          backLabel="Back to permissions"
          contentClassName="px-4 pb-4"
        >
          <FullModeConfirmContent
            onCancel={navigation.back}
            onConfirm={() => {
              onPermissionModeChange('full')
              if (openAt === 'permissions') handleOpenChange(false)
              else navigation.reset()
            }}
          />
        </SheetPage>
      ) : null}

      {page === 'agent' && agent ? (
        <SheetPage
          title="Agent"
          onBack={navigation.back}
          backLabel={backLabel}
          contentClassName="flex flex-col overflow-hidden"
        >
          <div ref={agent.pageRef} className="flex min-h-0 flex-1 flex-col" />
        </SheetPage>
      ) : null}

      {page === 'memory' && onMemoryBankChange ? (
        <SheetPage
          title="Memory"
          description="Choose which memory bank feeds the next turn."
          onBack={navigation.back}
          backLabel={backLabel}
          contentClassName="px-4 pb-4"
        >
          <BankPickerPanel
            value={memoryBank ?? null}
            disabled={disabled}
            onChange={(next) => {
              onMemoryBankChange(next)
              navigation.back()
            }}
          />
        </SheetPage>
      ) : null}

      {page === 'agent-options' ? (
        <SheetPage
          title="Mode"
          description="How the agent works in this chat."
          onBack={navigation.back}
          backLabel={backLabel}
        >
          {agentOptions ? (
            <AgentOptionsPanel
              options={agentOptions}
              running={running}
              disabled={agentOptionsDisabled}
            />
          ) : (
            <p className="px-5 pb-4 text-sm text-ink-faint">
              This agent has no options now.
            </p>
          )}
        </SheetPage>
      ) : null}

      {page === 'directory' && onWorkingDirChange ? (
        <SheetPage
          title="Working directory"
          description={
            worktreePicker?.enabled
              ? 'Choose a saved folder, browse for one, or pick a managed worktree.'
              : 'Choose a saved folder or browse for one.'
          }
          onBack={navigation.back}
          backLabel={backLabel}
          // Opened for this alone, it starts in its search field.
          focusBack={openAt !== 'directory'}
          contentClassName="overflow-hidden"
        >
          <DirectoryPicker
            value={workingDir ?? null}
            onChange={onWorkingDirChange}
            onSelect={leave}
            presentation="embedded"
            locked={workingDirLocked}
            disabled={disabled || workingDirLocked}
            externalError={workingDirError}
            defaultDir={defaultWorkingDir}
            worktrees={worktreePicker}
            noProject={workingDirNoProject}
          />
        </SheetPage>
      ) : null}
    </>
  )

  if (menu) {
    return (
      <ChatOptionsMenu
        open={open && !hidden}
        hidden={hidden}
        onOpenChange={handleOpenChange}
        atList={page === 'settings'}
        keepMounted={keeps}
        className={
          page === 'directory' ? 'h-[min(24rem,var(--available-height))]' : ''
        }
      >
        <div ref={contentRef} className="contents">
          <div
            hidden={page !== 'settings'}
            className="min-h-0 overflow-y-auto overscroll-contain"
          >
            {offReason ? (
              <p className="px-3 pt-2 pb-1 text-xs text-ink-faint">
                {offReason}
              </p>
            ) : null}
            {list}
          </div>
          {pages}
        </div>
      </ChatOptionsMenu>
    )
  }

  return (
    <BottomSheet open={open} onOpenChange={handleOpenChange}>
      <BottomSheetContent
        keepMounted={keeps}
        className={
          page === 'directory'
            ? 'mx-auto h-[min(36rem,calc(100dvh-1.5rem))] max-w-115'
            : 'mx-auto max-w-115'
        }
      >
        <div ref={contentRef} className="contents">
          {page === 'settings' || keeps ? (
            <SheetPage
              className={page === 'settings' ? undefined : 'hidden'}
              // The page in sight names the sheet.
              dialogSemantics={page === 'settings'}
              title="Chat settings"
              description={offReason ?? 'Applies to your next message.'}
              contentClassName="space-y-5 px-4 pb-1"
            >
              {list}
            </SheetPage>
          ) : null}
          {pages}
        </div>
      </BottomSheetContent>
    </BottomSheet>
  )
}
