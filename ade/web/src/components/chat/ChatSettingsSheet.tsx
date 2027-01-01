import {
  Bot,
  Brain,
  Camera,
  Image as ImageIcon,
  Paperclip,
  ShieldCheck,
  SlidersHorizontal,
  Workflow,
  Zap,
} from '@iii-workers/icons'
import { type ReactNode, useId, useState } from 'react'
import { FullModeConfirmContent } from '@/components/permissions/FullModeConfirmDialog'
import {
  PermissionModePickerPanel,
  RunsWithoutAskingRows,
} from '@/components/permissions/PermissionModePicker'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import { Switch } from '@/components/shadcn/switch'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import {
  SheetMenuGroup,
  SheetMenuRow,
  SheetPage,
  useSheetNavigation,
} from '@/components/ui/SheetNavigation'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import {
  formatMegabytes,
  MAX_ATTACHMENT_BYTES,
} from '@/lib/attachments/from-files'
import { requestsRule } from '@/lib/backend/acp-options'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { accountOf } from '@/lib/provider-accounts'
import { cn } from '@/lib/utils'
import { useUnsavedGuard } from '@/pages/Configuration/tabs/WorkersTab/useUnsavedGuard'
import {
  type ModelId,
  type ModelOption,
  SPEED_STANDARD,
  type SpeedLevel,
  type ThinkingLevel,
} from '@/types/chat'
import { AddProviderPanel } from './AddProviderPanel'
import { agentOptionsLabel } from './agent-options/AgentOptionsMenu'
import { AgentOptionsPanel } from './agent-options/AgentOptionsPanel'
import type { AgentOptionsHandle } from './agent-options/use-agent-options'
import { BankPickerPanel } from './BankPicker'
import { ComposerPickerListContext, PickerRow } from './ComposerPickerRow'
import { DirectoryPicker, type WorktreePickerOptions } from './DirectoryPicker'
import { AccountTag } from './ModelIdentity'
import { ModelMark } from './ModelMark'
import { ModelPickerPanel } from './ModelPicker'
import {
  formatProviderLabel,
  getModelPresentation,
  providerForModel,
} from './model-picker-presentation'
import { ProviderConfigurationPanel } from './ProviderConfigurationPanel'
import { toggledSpeed } from './SpeedControl'

type ChatSettingsPage =
  | 'settings'
  | 'model'
  | 'provider-config'
  | 'add-provider'
  | 'permissions'
  | 'full-permissions'
  | 'memory'
  | 'agent-options'
  | 'directory'

/** Where the files to add come from. */
export type AttachSource = 'photos' | 'camera' | 'files'

interface ChatSettingsSheetProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  model: ModelId | null
  modelOptions: ModelOption[]
  catalogLoading?: boolean
  permissionMode: PermissionMode
  permissionModeLoading?: boolean
  showPermissionMode?: boolean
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
  disabled?: boolean
  /** Disable only model/reasoning while leaving other chat settings usable. */
  modelDisabled?: boolean
  onModelChange: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  onMemoryBankChange?: (next: string | null) => void
  onWorkingDirChange?: (next: string) => void
  onThinkingLevelChange: (next: ThinkingLevel) => void
  onPermissionModeChange: (next: PermissionMode) => void
  /** A phone composer has no attach button of its own: it lives here. */
  onAttach?: (source: AttachSource) => void
  /** Attaching follows the editor, not the turn options: a queued message
 can still take files mid-stream. Defaults to `disabled`. */
  attachDisabled?: boolean
  /** Who answers; absent without a choice of agents. */
  agentName?: string
  /** Opens the composer's own agent picker. */
  onPickAgent?: () => void
  /** The harness, in a chat whose composer has no tray for it. */
  harnessPicker?: ReactNode
  /**
   * A worker's per-session controls (the decision model): on a phone they
   * live here instead of on the one-row toolbar.
   */
  controls?: ReactNode
  /** The same for the folder's own controls (the branch), with no tray. */
  projectControls?: ReactNode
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
  return (
    <section aria-labelledby={id} className={className}>
      <h3
        id={id}
        className="mb-2 px-0.5 font-sans text-body font-normal text-ink-faint"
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
 * Mobile chat settings as one dialog with an in-place navigation stack.
 * Every drill-in selector replaces the current page instead of opening a
 * competing portal, so pointer events and focus stay owned by one sheet.
 */
export function ChatSettingsSheet({
  open,
  onOpenChange,
  model,
  modelOptions,
  catalogLoading,
  permissionMode,
  permissionModeLoading,
  showPermissionMode = true,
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
  disabled,
  modelDisabled,
  onModelChange,
  onMemoryBankChange,
  onWorkingDirChange,
  onThinkingLevelChange,
  onPermissionModeChange,
  onAttach,
  attachDisabled,
  agentName,
  onPickAgent,
  harnessPicker,
  controls,
  projectControls,
  agentOptions,
  running = false,
  agentOptionsDisabled,
}: ChatSettingsSheetProps) {
  const navigation = useSheetNavigation<ChatSettingsPage>('settings')
  const [configurationProvider, setConfigurationProvider] = useState<
    string | null
  >(null)
  const configurationGuard = useUnsavedGuard()
  const providers = useConversationsCtxOptional()?.presentProviders ?? []
  const accounts = useModelAccounts(providers)
  const modelPresentation = getModelPresentation(model, modelOptions, providers)
  const modelProviderId = providerForModel(model ?? undefined)
  const modelAccount = accountOf(accounts, modelProviderId)
  const selectedModel = modelOptions.find((option) => option.id === model)
  /** What the Fast switch goes to; null for a model without it. */
  const otherSpeed = toggledSpeed(selectedModel, speed)
  const fastId = useId()
  const modelLocked = disabled || modelDisabled || catalogLoading
  const attachLocked = attachDisabled ?? disabled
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
      navigation.reset()
      setConfigurationProvider(null)
      onOpenChange(false)
    })
  }

  return (
    <BottomSheet open={open} onOpenChange={handleOpenChange}>
      <BottomSheetContent
        className={
          navigation.page === 'directory'
            ? 'mx-auto h-[min(36rem,calc(100dvh-1.5rem))] max-w-115'
            : 'mx-auto max-w-115'
        }
      >
        {navigation.page === 'settings' ? (
          <SheetPage
            title="Chat settings"
            description="Applies to your next message."
            contentClassName="space-y-5 px-4 pb-1"
          >
            {onAttach ? (
              <SettingsSection
                id="chat-settings-files"
                label="Add to the message"
              >
                <SheetMenuRow
                  label="Photos"
                  icon={<ImageIcon className="size-5" aria-hidden />}
                  disabled={attachLocked}
                  onClick={() => onAttach('photos')}
                />
                <SheetMenuRow
                  label="Camera"
                  icon={<Camera className="size-5" aria-hidden />}
                  disabled={attachLocked}
                  onClick={() => onAttach('camera')}
                />
                <SheetMenuRow
                  label="Files"
                  value={`Up to ${formatMegabytes(MAX_ATTACHMENT_BYTES)} each`}
                  icon={<Paperclip className="size-5" aria-hidden />}
                  disabled={attachLocked}
                  onClick={() => onAttach('files')}
                />
              </SettingsSection>
            ) : null}
            <SettingsSection id="chat-settings-chat" label="This chat">
              <SheetMenuRow
                label="Model"
                value={
                  <span className="inline-flex max-w-full items-center gap-1.5">
                    {!catalogLoading && modelPresentation.unavailable ? (
                      <span className="shrink-0 text-warn">Unavailable</span>
                    ) : null}
                    <span className="min-w-0 truncate">
                      {modelPresentation.label}
                    </span>
                    {modelAccount ? (
                      <AccountTag account={modelAccount} />
                    ) : null}
                  </span>
                }
                icon={
                  <ModelMark
                    modelId={model}
                    modelLabel={modelPresentation.label}
                    providerId={modelProviderId}
                    providerLabel={modelPresentation.provider ?? '?'}
                    providerIconSvg={
                      providers.find((p) => p.id === modelProviderId)?.icon_svg
                    }
                    className="size-5"
                  />
                }
                disabled={modelLocked}
                onClick={() => navigation.push('model')}
              />
              {onSpeedChange && otherSpeed && !modelDisabled ? (
                <label
                  htmlFor={fastId}
                  className="flex min-h-13 items-center gap-3.5 px-4 text-base font-medium text-ink"
                >
                  <span
                    className={cn(
                      'flex flex-1 items-center gap-3.5',
                      modelLocked && 'opacity-50',
                    )}
                  >
                    <Zap className="size-5 text-ink-faint" aria-hidden />
                    Fast
                  </span>
                  <Switch
                    id={fastId}
                    checked={otherSpeed === SPEED_STANDARD}
                    disabled={modelLocked}
                    onCheckedChange={() => onSpeedChange(otherSpeed)}
                  />
                </label>
              ) : null}
              {agentName && onPickAgent ? (
                <SheetMenuRow
                  label="Agent"
                  value={agentName}
                  icon={<Bot className="size-5" aria-hidden />}
                  onClick={onPickAgent}
                />
              ) : null}
              {harnessPicker ? (
                <PickerRow
                  icon={<Workflow className="size-5" aria-hidden />}
                  label="Harness"
                >
                  {harnessPicker}
                </PickerRow>
              ) : null}
              {showPermissionMode ? (
                <SheetMenuRow
                  label="Permissions"
                  value={<span className="capitalize">{permissionMode}</span>}
                  icon={<ShieldCheck className="size-5" aria-hidden />}
                  disabled={disabled || permissionModeLoading}
                  onClick={() => navigation.push('permissions')}
                />
              ) : null}
              {agentOptions ? (
                <SheetMenuRow
                  label="Mode"
                  value={[
                    agentOptionsLabel(agentOptions.view),
                    requestsRule(agentOptions.view),
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                  icon={<SlidersHorizontal className="size-5" aria-hidden />}
                  disabled={agentOptionsDisabled}
                  onClick={() => {
                    agentOptions.refresh()
                    navigation.push('agent-options')
                  }}
                />
              ) : null}
              {showMemoryBank && onMemoryBankChange ? (
                <SheetMenuRow
                  label="Memory"
                  value={memoryBank ?? 'Auto'}
                  icon={<Brain className="size-5" aria-hidden />}
                  disabled={disabled}
                  onClick={() => navigation.push('memory')}
                />
              ) : null}
              <ComposerPickerListContext.Provider value>
                {controls}
              </ComposerPickerListContext.Provider>
              {showWorkingDir && onWorkingDirChange ? (
                <SheetMenuRow
                  label="Working directory"
                  value={directoryName(workingDir)}
                  icon={<FolderGlyph className="size-5" />}
                  disabled={disabled || workingDirLocked}
                  onClick={() => navigation.push('directory')}
                />
              ) : null}
              <ComposerPickerListContext.Provider value>
                {projectControls}
              </ComposerPickerListContext.Provider>
            </SettingsSection>
          </SheetPage>
        ) : null}

        {navigation.page === 'model' ? (
          <SheetPage
            title="Model & reasoning"
            description="Choose the model, its reasoning effort and speed."
            onBack={navigation.back}
            backLabel="Back to chat settings"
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

        {navigation.page === 'add-provider' ? (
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

        {navigation.page === 'provider-config' && configurationProvider ? (
          <SheetPage
            title={
              formatProviderLabel(configurationProvider) ??
              configurationProvider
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

        {navigation.page === 'permissions' ? (
          <SheetPage
            title="Permissions"
            description="Control when functions require your approval."
            onBack={navigation.back}
            backLabel="Back to chat settings"
            contentClassName="px-4 pb-4"
          >
            <PermissionModePickerPanel
              value={permissionMode}
              disabled={disabled || permissionModeLoading}
              onRequestFull={() => navigation.push('full-permissions')}
              onChange={(next) => {
                onPermissionModeChange(next)
                navigation.back()
              }}
            />
            <RunsWithoutAskingRows onLeave={() => onOpenChange(false)} />
          </SheetPage>
        ) : null}

        {navigation.page === 'full-permissions' ? (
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
                navigation.reset()
              }}
            />
          </SheetPage>
        ) : null}

        {navigation.page === 'memory' && onMemoryBankChange ? (
          <SheetPage
            title="Memory"
            description="Choose which memory bank feeds the next turn."
            onBack={navigation.back}
            backLabel="Back to chat settings"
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

        {navigation.page === 'agent-options' ? (
          <SheetPage
            title="Mode"
            description="How the agent works in this chat."
            onBack={navigation.back}
            backLabel="Back to chat settings"
          >
            {agentOptions ? (
              <>
                <AgentOptionsPanel
                  options={agentOptions}
                  running={running}
                  permissionMode={
                    showPermissionMode && !permissionModeLoading
                      ? permissionMode
                      : null
                  }
                  disabled={agentOptionsDisabled}
                />
                <div className="px-4 pb-4">
                  <RunsWithoutAskingRows onLeave={() => onOpenChange(false)} />
                </div>
              </>
            ) : (
              <p className="px-5 pb-4 text-sm text-ink-faint">
                This agent has no options now.
              </p>
            )}
          </SheetPage>
        ) : null}

        {navigation.page === 'directory' && onWorkingDirChange ? (
          <SheetPage
            title="Working directory"
            description={
              worktreePicker?.enabled
                ? 'Choose a saved folder, browse for one, or pick a managed worktree.'
                : 'Choose a saved folder or browse for one.'
            }
            onBack={navigation.back}
            backLabel="Back to chat settings"
            contentClassName="overflow-hidden"
          >
            <DirectoryPicker
              value={workingDir ?? null}
              onChange={onWorkingDirChange}
              onSelect={navigation.back}
              presentation="embedded"
              locked={workingDirLocked}
              disabled={disabled || workingDirLocked}
              externalError={workingDirError}
              defaultDir={defaultWorkingDir}
              worktrees={worktreePicker}
            />
          </SheetPage>
        ) : null}
      </BottomSheetContent>
    </BottomSheet>
  )
}
