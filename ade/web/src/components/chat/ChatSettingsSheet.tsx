import {
  Brain,
  Paperclip,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  SquarePen,
} from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { FullModeConfirmContent } from '@/components/permissions/FullModeConfirmDialog'
import { PermissionModePickerPanel } from '@/components/permissions/PermissionModePicker'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import {
  SheetMenuGroup,
  SheetMenuRow,
  SheetPage,
  useSheetNavigation,
} from '@/components/ui/SheetNavigation'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import type { ProviderListEntry } from '@/lib/models-catalog'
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
import type { SeveralModels } from './composer/host'
import { DirectoryPicker, type WorktreePickerOptions } from './DirectoryPicker'
import { ModelIdentityMeta } from './ModelIdentity'
import { ModelPickerPanel } from './ModelPicker'
import type { ProviderOptionSelection } from './model-picker/lib/types'
import type { HarnessChoice } from './model-picker/types'
import {
  formatProviderLabel,
  getModelPresentation,
  providerForModel,
} from './model-picker-presentation'
import { ProviderConfigurationPanel } from './ProviderConfigurationPanel'
import { ProviderIcon } from './ProviderIcon'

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

const MODEL_PAGES: ReadonlySet<ChatSettingsPage> = new Set([
  'model',
  'add-provider',
  'provider-config',
])

interface ChatSettingsSheetProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  model: ModelId | null
  modelOptions: ModelOption[]
  /** The chat's harness, whose favorites the model page shows. */
  harness?: string
  /** Every harness, when this chat can choose one. */
  harnessChoice?: HarnessChoice
  /** Why the model can't be changed; its page still opens and says so. */
  modelLockedReason?: string | null
  /** See `ComposerModelsHost.switching`. */
  modelSwitching?: boolean
  severalModels?: SeveralModels
  /** The harness's own providers; absent for iii's, which are set up here. */
  modelProviders?: ProviderListEntry[]
  showReasoningEffort?: boolean
  catalogLoading?: boolean
  /** Absent while it isn't known: then none is shown. */
  permissionMode: PermissionMode | undefined
  permissionModeLoading?: boolean
  showPermissionMode?: boolean
  thinkingLevel: ThinkingLevel
  /** The chat's chosen speed; see `ModelPickerProps.speed`. */
  speed?: SpeedLevel
  onSpeedChange?: (next: SpeedLevel) => void
  /** See `ComposerModelsHost.modelOptions`; `modelOptions` here is the catalog. */
  modelOptionChoices?: ProviderOptionSelection[]
  onModelOptionsChange?: (next: ProviderOptionSelection[]) => void
  modelOptionsError?: string | null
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
  onAttachFiles?: () => void
  /** Send what is written and go on in another new chat: the way to it
      without a keyboard. Absent where that isn't offered. */
  onStartInBackground?: () => void
  /** Attaching follows the editor, not the turn options: a queued message
 can still take files mid-stream. Defaults to `disabled`. */
  attachDisabled?: boolean
  /**
   * A worker's per-session controls (the judge picker): on a phone they
   * live here, under the model, instead of on the one-row toolbar.
   */
  controls?: ReactNode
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
        className="mb-2 px-1 font-sans text-meta font-medium text-ink-ghost"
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
  harness,
  harnessChoice,
  modelLockedReason,
  modelSwitching,
  severalModels,
  modelProviders,
  showReasoningEffort,
  catalogLoading,
  permissionMode,
  permissionModeLoading,
  showPermissionMode = true,
  thinkingLevel,
  speed,
  onSpeedChange,
  modelOptionChoices,
  onModelOptionsChange,
  modelOptionsError,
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
  onAttachFiles,
  onStartInBackground,
  attachDisabled,
  controls,
  agentOptions,
  running = false,
  agentOptionsDisabled,
}: ChatSettingsSheetProps) {
  const navigation = useSheetNavigation<ChatSettingsPage>('settings')
  const [configurationProvider, setConfigurationProvider] = useState<
    string | null
  >(null)
  const configurationGuard = useUnsavedGuard()
  const ctxProviders = useConversationsCtxOptional()?.presentProviders ?? []
  const providers = modelProviders ?? ctxProviders
  const modelOff = (disabled && !modelLockedReason) || modelDisabled
  const accounts = useModelAccounts(providers)
  const modelPresentation = getModelPresentation(model, modelOptions, providers)
  // A harness that chooses its own model lists none, so none is missing.
  const modelMissing =
    !catalogLoading &&
    modelPresentation.unavailable === true &&
    harnessChoice?.entries.find(({ id }) => id === harness)?.capabilities
      .model !== false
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
      navigation.reset()
      setConfigurationProvider(null)
      onOpenChange(false)
    })
  }

  return (
    <BottomSheet open={open} onOpenChange={handleOpenChange}>
      <BottomSheetContent
        className={cn(
          'mx-auto max-w-115',
          navigation.page === 'directory' &&
            'h-[min(36rem,calc(100dvh-1.5rem))]',
          // The composer's model sheet, and like it one height on all three
          // pages: a search or a short list does not resize it.
          MODEL_PAGES.has(navigation.page) && 'h-[min(82dvh,720px)]',
        )}
      >
        {navigation.page === 'settings' ? (
          <SheetPage
            title="Chat settings"
            description="Applies to your next message."
            contentClassName="space-y-5 px-4 pb-1"
          >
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
            {onStartInBackground ? (
              <SettingsSection id="chat-settings-send" label="Send">
                <SheetMenuRow
                  label="Start in background"
                  icon={<SquarePen className="size-4.5" aria-hidden />}
                  disabled={disabled}
                  onClick={onStartInBackground}
                />
              </SettingsSection>
            ) : null}
            <SettingsSection id="chat-settings-model" label="Model">
              <SheetMenuRow
                label={modelPresentation.label}
                value={
                  modelPresentation.provider ? (
                    <span className="inline-flex items-center gap-1.5">
                      <ModelIdentityMeta
                        providerId={modelProviderId}
                        providerLabel={modelPresentation.provider}
                        provider={providers.find(
                          (p) => p.id === modelProviderId,
                        )}
                        account={accountOf(accounts, modelProviderId)}
                      />
                      {modelMissing ? (
                        <span className="text-warn">Unavailable</span>
                      ) : null}
                    </span>
                  ) : undefined
                }
                icon={<Sparkles className="size-4.5" aria-hidden />}
                disabled={modelOff || (catalogLoading && !harnessChoice)}
                onClick={() => {
                  harnessChoice?.onOpen()
                  navigation.push('model')
                }}
              />
            </SettingsSection>
            {controls ? (
              <SettingsSection id="chat-settings-session" label="Session">
                <div className="flex flex-wrap items-center gap-2 px-1 py-1">
                  {controls}
                </div>
              </SettingsSection>
            ) : null}

            {showPermissionMode ||
            (showMemoryBank && onMemoryBankChange) ||
            agentOptions ? (
              <SettingsSection id="chat-settings-behavior" label="Behavior">
                {showPermissionMode ? (
                  <SheetMenuRow
                    label="Permissions"
                    value={
                      <span className="capitalize">
                        {permissionMode ??
                          (permissionModeLoading ? '…' : 'Unknown')}
                      </span>
                    }
                    icon={<ShieldCheck className="size-4.5" aria-hidden />}
                    disabled={disabled || permissionModeLoading}
                    onClick={() => navigation.push('permissions')}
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
                    icon={
                      <SlidersHorizontal className="size-4.5" aria-hidden />
                    }
                    disabled={agentOptionsDisabled}
                    onClick={() => {
                      agentOptions.refresh()
                      navigation.push('agent-options')
                    }}
                  />
                ) : null}
              </SettingsSection>
            ) : null}

            {showWorkingDir && onWorkingDirChange ? (
              <SettingsSection
                id="chat-settings-environment"
                label="Environment"
              >
                <SheetMenuRow
                  label="Working directory"
                  value={directoryName(workingDir)}
                  icon={<FolderGlyph className="size-4.5" />}
                  disabled={disabled || workingDirLocked}
                  onClick={() => navigation.push('directory')}
                />
              </SettingsSection>
            ) : null}
          </SheetPage>
        ) : null}

        {navigation.page === 'model' ? (
          <SheetPage
            title="Model & reasoning"
            description="Choose the model and its options."
            onBack={navigation.back}
            backLabel="Back to chat settings"
            contentClassName="flex overflow-hidden"
          >
            <ModelPickerPanel
              onClose={() => handleOpenChange(false)}
              value={model}
              options={modelOptions}
              harness={harness}
              choice={harnessChoice}
              providers={modelProviders}
              lockedReason={
                modelLockedReason ??
                (modelOff ? 'The model can’t be changed right now.' : null)
              }
              switching={modelSwitching}
              several={severalModels}
              thinkingLevel={thinkingLevel}
              onChange={(next, effort) => {
                const result = onModelChange(next, effort)
                if (result instanceof Promise) handleOpenChange(false)
                return result
              }}
              onThinkingLevelChange={onThinkingLevelChange}
              speed={speed}
              onSpeedChange={onSpeedChange}
              modelOptions={modelOptionChoices}
              onModelOptionsChange={onModelOptionsChange}
              optionsError={modelOptionsError}
              takesEffort={showReasoningEffort}
              showProviderConfiguration={modelProviders === undefined}
              onAddProvider={() => navigation.push('add-provider')}
              loading={catalogLoading}
            />
          </SheetPage>
        ) : null}

        {navigation.page === 'add-provider' ? (
          <SheetPage
            title="Providers"
            description="Set one up, or add another from the workers registry."
            onBack={navigation.back}
            backLabel="Back to models"
            contentClassName="flex flex-col overflow-hidden"
          >
            {/* iii's own, also in an agent's chat; the registry's list
                leaves out what is there already. */}
            {ctxProviders.length > 0 ? (
              <div className="max-h-2/5 shrink-0 overflow-y-auto px-4 pb-3">
                <SheetMenuGroup>
                  {ctxProviders.map((provider) => (
                    <SheetMenuRow
                      key={provider.id}
                      label={
                        formatProviderLabel(provider.id) ??
                        provider.display_name
                      }
                      value={provider.configured === false ? 'Not set up' : ''}
                      icon={
                        <ProviderIcon
                          iconSvg={provider.icon_svg}
                          label={provider.display_name ?? provider.id}
                          providerId={provider.id}
                        />
                      }
                      onClick={() => openProviderConfiguration(provider.id)}
                    />
                  ))}
                </SheetMenuGroup>
              </div>
            ) : null}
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
            backLabel="Back to providers"
            contentClassName="flex overflow-hidden"
          >
            <ProviderConfigurationPanel
              providerId={configurationProvider}
              onDirtyChange={configurationGuard.setDirty}
              // Or a long save error widens it past the sheet, buttons and all.
              className="min-w-0"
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
