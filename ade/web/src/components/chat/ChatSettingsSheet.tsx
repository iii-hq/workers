import {
  Brain,
  Paperclip,
  ShieldQuestion,
  SlidersHorizontal,
  Sparkles,
  SquarePen,
} from '@iii-workers/icons'
import { type ReactNode, useLayoutEffect, useState } from 'react'
import { FullModeConfirmContent } from '@/components/permissions/FullModeConfirmDialog'
import { PERMISSION_MODE_ICONS } from '@/components/permissions/PermissionButton'
import { PermissionModePickerPanel } from '@/components/permissions/PermissionModePicker'
import {
  openPermissionNote,
  PermissionNoteIcon,
} from '@/components/permissions/PermissionNotePill'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import {
  SheetMenuGroup,
  SheetMenuRow,
  SheetPage,
  useSheetNavigation,
} from '@/components/ui/SheetNavigation'
import { useModelAccounts } from '@/hooks/use-provider-accounts-value'
import { requestsRule } from '@/lib/backend/acp-options'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import {
  type PermissionNote,
  permissionNoteLeadsTo,
} from '@/lib/chat-permissions'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { accountOf } from '@/lib/provider-accounts'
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
  | 'memory'
  | 'agent-options'

interface ChatSettingsSheetProps {
  open: boolean
  /** The page it opens on; the permissions have a button of their own. */
  openAt?: 'settings' | 'permissions'
  onOpenChange: (open: boolean) => void
  model: ModelId | null
  modelOptions: ModelOption[]
  catalogLoading?: boolean
  /** `null`: not known, so none is shown as chosen. */
  permissionMode: PermissionMode | null
  permissionModeLoading?: boolean
  showPermissionMode?: boolean
  /** Shown in place of the mode in a chat it does not decide. */
  permissionNote?: PermissionNote | null
  thinkingLevel: ThinkingLevel
  /** The chat's chosen speed; see `ModelPickerProps.speed`. */
  speed?: SpeedLevel
  onSpeedChange?: (next: SpeedLevel) => void
  showMemoryBank?: boolean
  memoryBank?: string | null
  disabled?: boolean
  /** Disable only model/reasoning while leaving other chat settings usable. */
  modelDisabled?: boolean
  onModelChange: (next: ModelId, thinkingLevel?: ThinkingLevel) => unknown
  onMemoryBankChange?: (next: string | null) => void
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

/**
 * Mobile chat settings as one dialog with an in-place navigation stack.
 * Every drill-in selector replaces the current page instead of opening a
 * competing portal, so pointer events and focus stay owned by one sheet.
 */
export function ChatSettingsSheet({
  open,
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
  showMemoryBank,
  memoryBank,
  disabled,
  modelDisabled,
  onModelChange,
  onMemoryBankChange,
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
  const { push } = navigation
  const ModeIcon =
    permissionModeLoading || permissionMode === null
      ? ShieldQuestion
      : PERMISSION_MODE_ICONS[permissionMode]
  useLayoutEffect(() => {
    if (open && openAt === 'permissions') push('permissions')
  }, [open, openAt, push])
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
      navigation.reset()
      setConfigurationProvider(null)
      onOpenChange(false)
    })
  }

  return (
    <BottomSheet open={open} onOpenChange={handleOpenChange}>
      <BottomSheetContent className="mx-auto max-w-115">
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
            {controls ? (
              <SettingsSection id="chat-settings-session" label="Session">
                <div className="flex flex-wrap items-center gap-2 px-1 py-1">
                  {controls}
                </div>
              </SettingsSection>
            ) : null}

            {showPermissionMode ||
            permissionNote ||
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
                          {permissionNote.description}{' '}
                          {permissionNoteLeadsTo(permissionNote)}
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
                        {permissionModeLoading
                          ? 'Loading'
                          : (permissionMode ?? 'Unknown')}
                      </span>
                    }
                    icon={<ModeIcon className="size-4.5" aria-hidden />}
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
                    value={[
                      agentOptionsLabel(agentOptions.view),
                      requestsRule(agentOptions.view),
                    ]
                      .filter(Boolean)
                      .join(' · ')}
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
                if (result instanceof Promise) {
                  navigation.reset()
                  onOpenChange(false)
                }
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
                // Opened for this choice alone: done with it.
                if (openAt === 'permissions') handleOpenChange(false)
                else navigation.back()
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
                if (openAt === 'permissions') handleOpenChange(false)
                else navigation.reset()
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
                permissionMode={
                  showPermissionMode && !permissionModeLoading
                    ? permissionMode
                    : null
                }
                disabled={agentOptionsDisabled}
              />
            ) : (
              <p className="px-5 pb-4 text-sm text-ink-faint">
                This agent has no options now.
              </p>
            )}
          </SheetPage>
        ) : null}
      </BottomSheetContent>
    </BottomSheet>
  )
}
