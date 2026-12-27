import { ArrowUpRight } from '@iii-workers/icons'
import { type Msg, msg, part, plural, T, useGT, useMessages } from 'gt-react'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { AutocompactDialog } from '@/components/chat/AutocompactDialog'
import { ClaudeAccountsDialog } from '@/components/chat/ClaudeAccountsDialog'
import { FullModeConfirmDialog } from '@/components/permissions/FullModeConfirmDialog'
import { ProjectDialog } from '@/components/projects/ProjectDialog'
import { ProjectDot } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { Switch } from '@/components/shadcn/switch'
import { Pressable } from '@/components/ui/Pressable'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { hashForWorkersConfiguration } from '@/hooks/use-hash-route'
import { useTabLimit } from '@/hooks/use-tab-limit'
import type { ThemePreference } from '@/hooks/use-theme'
import { useShownLanguage } from '@/i18n/language'
import {
  SETTINGS_TITLE as AUTOCOMPACT_TITLE,
  settingsRowText as autocompactRowText,
} from '@/lib/autocompact'
import { getDefaultBackend } from '@/lib/backend'
import {
  autoAllowSeedFromRules,
  loadApprovalGateDefaults,
  saveApprovalGateDefaults,
} from '@/lib/backend/approval-gate-config'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { type ChatProject, tildePath } from '@/lib/backend/projects'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { SCREEN_TITLE } from '@/lib/claude-accounts-words'
import {
  loadCompletionBellEnabled,
  playCompletionBell,
  saveCompletionBellEnabled,
  subscribeCompletionBellPreference,
} from '@/lib/completion-bell'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import {
  type NewChatMode,
  saveNewChatMode,
  useNewChatMode,
} from '@/lib/new-chat-mode'
import { requestOnboardingWizard } from '@/lib/onboarding/open'
import { type SendKey, saveSendKey, useSendKey } from '@/lib/send-key'
import {
  loadUiSoundsEnabled,
  playUiSound,
  saveUiSoundsEnabled,
  subscribeUiSoundsPreference,
} from '@/lib/ui-sounds'
import {
  SettingsList,
  SettingsPageBody,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import { AllowlistDialog } from './AllowlistDialog'
import { DateTimeRows } from './DateTimeRows'
import { HarnessesSection } from './HarnessesSection'
import { LanguageRow } from './LanguageRow'
import { SkipPermissionsRow } from './SkipPermissionsRow'

// Provider credentials + settings live in the llm-router configuration entry.
const HARNESS_CONFIG_HASH = hashForWorkersConfiguration('llm-router')
// Shell's permanent `fs.host_roots` list — do NOT build a second editor for
// it here; deep-link to the worker-owned configuration interface instead.
const SHELL_CONFIG_HASH = hashForWorkersConfiguration('ide')
// The workspace tab limit lives in the ADE's own configuration entry
// (`tabs.limit`), edited through its schema-driven form like the port.
const TAB_LIMIT_CONFIG_HASH = hashForWorkersConfiguration('console', [
  'tabs',
  'limit',
])

type Label = string | Msg

const THEME_OPTIONS: { value: ThemePreference; label: Label }[] = [
  { value: 'light', label: msg({ context: 'colour theme' })`Light` },
  { value: 'system', label: msg({ context: 'follow the device' })`System` },
  { value: 'dark', label: msg({ context: 'colour theme' })`Dark` },
]

const NEW_CHAT_MODE_OPTIONS: { value: NewChatMode; label: Label }[] = [
  { value: 'page', label: msg('Blank chat') },
  { value: 'dialog', label: msg('Quick dialog') },
]

/* Spelled out rather than as key caps, so the closed trigger reads at a
 glance; Cmd on a Mac, Ctrl everywhere else. */
function buildSendKeyOptions(): { value: SendKey; label: string }[] {
  const mac = shortcutPlatform() === 'mac'
  return [
    { value: 'enter', label: 'Enter' },
    { value: 'mod-enter', label: `${mac ? 'Cmd' : 'Ctrl'} + Enter` },
    { value: 'alt-enter', label: `${mac ? 'Option' : 'Alt'} + Enter` },
    { value: 'shift-enter', label: 'Shift + Enter' },
  ]
}

const PERMISSION_MODE_OPTIONS: { value: PermissionMode; label: Label }[] = [
  { value: 'manual', label: msg({ context: 'permission mode' })`Manual` },
  { value: 'auto', label: msg({ context: 'permission mode' })`Auto` },
  { value: 'full', label: msg({ context: 'permission mode' })`Full` },
]

/** The options of a dropdown, in the page's language. */
function useOptions<Value extends string>(
  options: readonly { value: Value; label: Label }[],
) {
  const m = useMessages()
  return options.map(({ value, label }) => ({ value, label: m(label) }))
}

/* A row's dropdown: the shadcn trigger at Linear's width, white on the
 card so it reads as a control and not a chip. */
const ROW_SELECT_TRIGGER =
  'h-9 min-w-40 border-border bg-card text-sm hover:bg-surface-hover'

interface ConsoleSettingsTabProps {
  theme: ThemePreference
  onThemeChange: (next: ThemePreference) => void
  /** Close settings: "Run setup" closes them before the wizard opens, so
   *  the chat or tour it starts is not hidden behind this page. */
  onClose?: () => void
}

/**
 * Console-level preferences: theme, sounds, permission defaults, workspace
 * limits and links into the worker-owned provider and filesystem forms.
 * Extracted from the modal shell so global Settings can host worker sections
 * and future surfaces without nesting unrelated logic.
 */
export function ConsoleSettingsTab({
  theme,
  onThemeChange,
  onClose,
}: ConsoleSettingsTabProps) {
  // The permissions section only applies when the optional approval-gate worker
  // is connected (it owns `approval::*` + the config entry). Absent → hide the
  // whole section and skip the config read so it can't error. Outside the
  // provider (Storybook) the context is null; treat that as available.
  const ctx = useConversationsCtxOptional()
  const approvalGateAvailable = ctx ? ctx.approvalGateAvailable : true
  const tabLimit = useTabLimit()
  // Chat › Projects and Session descriptions (chat-projects §1.3.7): only on
  // an engine that has them.
  const realBackend = getDefaultBackend().id === 'real'
  const chatCaps = useChatCapabilities(realBackend)
  const chatProjects = useChatProjects(realBackend)
  const chatSettings = useChatSettings(realBackend)
  const [projectDialog, setProjectDialog] = useState<{
    project: ChatProject | null
  } | null>(null)
  const [descriptionsError, setDescriptionsError] = useState<string | null>(
    null,
  )
  // Chat › Claude Code accounts (chat-projects §4.3.1): on an engine with
  // `harness::retry`; the dialog says what tmux needs short of the whole
  // feature (§4.3.6).
  const [claudeAccountsOpen, setClaudeAccountsOpen] = useState(false)
  // Chat › Auto-compact (chat-projects §3.3.1): on a phase-3 harness that
  // also has the chat settings, where the global value is written.
  const [autocompactOpen, setAutocompactOpen] = useState(false)
  const newChatMode = useNewChatMode()
  const sendKey = useSendKey()
  const sendKeyOptions = useMemo(buildSendKeyOptions, [])
  const gt = useGT()
  const language = useShownLanguage()
  const themeOptions = useOptions(THEME_OPTIONS)
  const newChatOptions = useOptions(NEW_CHAT_MODE_OPTIONS)
  const permissionOptions = useOptions(PERMISSION_MODE_OPTIONS)

  // Deployment defaults from the approval-gate configuration entry (single source).
  const [defaultMode, setDefaultMode] = useState<PermissionMode>('manual')
  const [allowlist, setAllowlist] = useState<string[]>([])
  // True only once the saved defaults are in hand. Until then (and after a
  // failed load) the mode and allowlist stay read-only: a write made against
  // the placeholders would replace the real allowlist with an empty one.
  const [loaded, setLoaded] = useState(false)
  const [pendingFull, setPendingFull] = useState(false)
  const [completionBellEnabled, setCompletionBellEnabled] = useState(
    loadCompletionBellEnabled,
  )

  useEffect(
    () =>
      subscribeCompletionBellPreference(() => {
        setCompletionBellEnabled(loadCompletionBellEnabled())
      }),
    [],
  )

  const handleCompletionBellChange = useCallback((enabled: boolean) => {
    setCompletionBellEnabled(enabled)
    saveCompletionBellEnabled(enabled)
  }, [])

  const [uiSoundsEnabled, setUiSoundsEnabled] = useState(loadUiSoundsEnabled)

  useEffect(
    () =>
      subscribeUiSoundsPreference(() => {
        setUiSoundsEnabled(loadUiSoundsEnabled())
      }),
    [],
  )

  const handleUiSoundsChange = useCallback((enabled: boolean) => {
    setUiSoundsEnabled(enabled)
    saveUiSoundsEnabled(enabled)
    // Turning them on answers with the cue itself.
    if (enabled) playUiSound('switch')
  }, [])

  useEffect(() => {
    if (!approvalGateAvailable) return
    let cancelled = false
    void (async () => {
      try {
        const cfg = await loadApprovalGateDefaults()
        if (cancelled) return
        setDefaultMode(cfg.defaultMode)
        setAllowlist(cfg.allowlist)
        setLoaded(true)
      } catch (err) {
        console.error(
          '[console-settings] failed to load approval-gate config',
          err,
        )
      }
    })()
    return () => {
      cancelled = true
    }
  }, [approvalGateAvailable])

  const persistDefaults = useCallback(
    async (mode: PermissionMode, list: string[]) => {
      try {
        const next = await saveApprovalGateDefaults(mode, list)
        setDefaultMode(next.default_mode)
        setAllowlist(autoAllowSeedFromRules(next.rules))
      } catch (err) {
        console.error(
          '[console-settings] failed to save approval-gate config',
          err,
        )
      }
    },
    [],
  )

  const commitMode = useCallback(
    (next: PermissionMode) => {
      setDefaultMode(next)
      void persistDefaults(next, allowlist)
    },
    [allowlist, persistDefaults],
  )

  // Full mode skips every prompt, so it asks once before it becomes the
  // default for new conversations.
  const handleModeChange = useCallback(
    (next: PermissionMode) => {
      if (next === defaultMode) return
      if (next === 'full') {
        setPendingFull(true)
        return
      }
      commitMode(next)
    },
    [commitMode, defaultMode],
  )

  const addAllow = useCallback(
    (functionId: string) => {
      setAllowlist((prev) => {
        if (prev.includes(functionId)) return prev
        const next = [...prev, functionId]
        void persistDefaults(defaultMode, next)
        return next
      })
    },
    [defaultMode, persistDefaults],
  )

  const removeAllow = useCallback(
    (functionId: string) => {
      setAllowlist((prev) => {
        if (!prev.includes(functionId)) return prev
        const next = prev.filter((id) => id !== functionId)
        void persistDefaults(defaultMode, next)
        return next
      })
    },
    [defaultMode, persistDefaults],
  )

  const [allowlistOpen, setAllowlistOpen] = useState(false)

  return (
    <SettingsPageBody lang={language}>
      <SettingsSection id={GENERAL_ANCHOR.appearance} title={gt`Appearance`}>
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.theme}
            label={gt`Interface theme`}
            description={gt`System matches your device.`}
            control={
              <Select
                value={theme}
                onValueChange={(value) =>
                  onThemeChange(value as ThemePreference)
                }
                items={themeOptions}
              >
                <SelectTrigger
                  aria-label={gt`Interface theme`}
                  className={ROW_SELECT_TRIGGER}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="end" lang={language}>
                  {themeOptions.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            }
          />
          <LanguageRow />
          <DateTimeRows />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        id={GENERAL_ANCHOR.notifications}
        title={gt`Notifications`}
        description={gt`Sounds only. No browser permission needed.`}
      >
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.completionBell}
            label={gt`Completion bell`}
            description={gt`Rings when a chat finishes. Errors use a different tone.`}
            layout="inline"
            control={
              <Switch
                aria-label={gt`Completion bell`}
                checked={completionBellEnabled}
                onCheckedChange={handleCompletionBellChange}
              />
            }
          />
          <SettingsRow
            id={GENERAL_ANCHOR.uiSounds}
            label={gt`Interface sounds`}
            description={gt`Soft sounds when you open or switch models.`}
            layout="inline"
            control={
              <Switch
                aria-label={gt`Interface sounds`}
                checked={uiSoundsEnabled}
                onCheckedChange={handleUiSoundsChange}
              />
            }
          />
          <SettingsRow
            id={GENERAL_ANCHOR.soundCheck}
            label={gt`Sound check`}
            description={gt`Play the bell to test your sound.`}
            action={
              <Button
                type="button"
                variant="outline"
                onClick={() => void playCompletionBell('completed', true)}
              >
                <T>Test bell</T>
              </Button>
            }
          />
        </SettingsList>
      </SettingsSection>

      <HarnessesSection onClose={onClose} />

      <SettingsSection id={GENERAL_ANCHOR.chat} title={gt`Chat`}>
        <ProjectDialog
          open={projectDialog !== null}
          onOpenChange={(open) => {
            if (!open) setProjectDialog(null)
          }}
          project={projectDialog?.project ?? null}
          projects={chatProjects.projects}
          conversations={ctx?.conversations ?? []}
        />
        <ClaudeAccountsDialog
          open={claudeAccountsOpen}
          onOpenChange={setClaudeAccountsOpen}
        />
        {chatCaps.autocompact && chatCaps.chatSettings ? (
          <AutocompactDialog
            open={autocompactOpen}
            onOpenChange={setAutocompactOpen}
          />
        ) : null}
        <SettingsList>
          {chatProjects.available ? (
            <SettingsRow
              id={GENERAL_ANCHOR.projects}
              label={gt`Projects`}
              description={gt`Group folders and the chats started in them.`}
              layout="stacked"
              control={
                <ul className="flex w-full flex-col gap-0.5">
                  {chatProjects.projects.map((project) => (
                    <li key={project.id}>
                      <Pressable
                        onClick={() => setProjectDialog({ project })}
                        aria-label={gt`Edit project ${{ name: project.name }}`}
                        className="flex min-h-11 w-full items-center gap-2.5 rounded-md px-2 text-left hover:bg-surface-hover"
                      >
                        <ProjectDot color={project.color} />
                        <span className="shrink-0 text-sm font-medium text-ink">
                          {project.name}
                        </span>
                        <span className="min-w-0 flex-1 truncate font-mono text-xs text-ink-faint">
                          {project.folders.map(tildePath).join(', ')}
                        </span>
                      </Pressable>
                    </li>
                  ))}
                  <li className="pt-1">
                    <Button
                      type="button"
                      variant="outline"
                      onClick={() => setProjectDialog({ project: null })}
                    >
                      <T>New project</T>
                    </Button>
                  </li>
                </ul>
              }
            />
          ) : null}
          {chatCaps.harnessRetry ? (
            <SettingsRow
              id={GENERAL_ANCHOR.claudeAccounts}
              label={<span lang="en">{SCREEN_TITLE}</span>}
              description={gt`Sign in, and pick an account per project.`}
              action={
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => setClaudeAccountsOpen(true)}
                >
                  {gt({ context: 'button, opens a window' })`Open`}
                </Button>
              }
            />
          ) : null}
          {/* Beside the accounts: Claude Code's other setting
              (claude-code-skip-permissions §5). */}
          <SkipPermissionsRow />
          {chatCaps.autocompact && chatCaps.chatSettings ? (
            <SettingsRow
              id={GENERAL_ANCHOR.autocompact}
              label={<span lang="en">{AUTOCOMPACT_TITLE}</span>}
              description={
                <span lang="en">
                  {autocompactRowText(
                    chatSettings.loaded ? chatSettings.autocompact : undefined,
                  )}
                </span>
              }
              action={
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => setAutocompactOpen(true)}
                >
                  {gt({ context: 'button, opens a window' })`Open`}
                </Button>
              }
            />
          ) : null}
          {chatCaps.chatSettings && chatCaps.setDescription ? (
            <SettingsRow
              id={GENERAL_ANCHOR.sessionDescriptions}
              label={gt`Session descriptions`}
              description={
                descriptionsError !== null
                  ? gt`Not saved: ${{ reason: descriptionsError }}`
                  : gt`A one-line summary on each chat. Ones you edit stay yours.`
              }
              control={
                <span className="flex items-center gap-3 text-sm text-ink">
                  <label
                    htmlFor={`${GENERAL_ANCHOR.sessionDescriptions}-switch`}
                  >
                    <T>Agents keep descriptions up to date</T>
                  </label>
                  <Switch
                    id={`${GENERAL_ANCHOR.sessionDescriptions}-switch`}
                    aria-label={gt`Agents keep descriptions up to date`}
                    checked={chatSettings.agentWrites}
                    onCheckedChange={(checked) => {
                      setDescriptionsError(null)
                      void chatSettings
                        .setAgentWrites(checked === true)
                        .catch((err: unknown) =>
                          setDescriptionsError(
                            err instanceof Error ? err.message : String(err),
                          ),
                        )
                    }}
                  />
                </span>
              }
            />
          ) : null}
          <SettingsRow
            id={GENERAL_ANCHOR.sendKey}
            label={gt`Send messages with`}
            description={
              sendKey === 'enter'
                ? gt`Enter sends; Shift + Enter adds a new line.`
                : gt`${{ keys: sendKeyOptions.find((option) => option.value === sendKey)?.label ?? '' }} sends; Enter adds a new line.`
            }
            control={
              <Select
                value={sendKey}
                onValueChange={(value) => saveSendKey(value as SendKey)}
                items={sendKeyOptions}
              >
                <SelectTrigger
                  aria-label={gt`Send messages with`}
                  className={ROW_SELECT_TRIGGER}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="end" lang={language}>
                  {sendKeyOptions.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            }
          />
        </SettingsList>
      </SettingsSection>

      {approvalGateAvailable ? (
        <SettingsSection
          id={GENERAL_ANCHOR.permissions}
          title={gt`Permissions`}
          description={gt`Applies to new chats.`}
        >
          <SettingsList>
            <SettingsRow
              id={GENERAL_ANCHOR.defaultMode}
              label={gt`Default mode`}
              description={gt`Manual always asks. Auto runs allowlisted functions. Full never asks.`}
              control={
                <Select
                  value={loaded ? defaultMode : 'manual'}
                  disabled={!loaded}
                  onValueChange={(value) =>
                    handleModeChange(value as PermissionMode)
                  }
                  items={permissionOptions}
                >
                  <SelectTrigger
                    aria-label={gt`Default permission mode`}
                    className={ROW_SELECT_TRIGGER}
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent align="end" lang={language}>
                    {permissionOptions.map((option) => (
                      <SelectItem key={option.value} value={option.value}>
                        {option.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              }
            />
            {/* Always on view: a chat switched to Auto from its composer
                runs this list too, whatever the default mode is. */}
            <SettingsRow
              id={GENERAL_ANCHOR.allowlist}
              label={gt`Auto-mode allowlist`}
              description={gt`Functions Auto mode runs without asking.`}
              meta={
                allowlist.length === 0
                  ? gt`No functions selected`
                  : gt`${plural(
                      { count: allowlist.length },
                      {
                        one: part`${{ count: allowlist.length }} function selected`,
                        other: part`${{ count: allowlist.length }} functions selected`,
                      },
                    )}`
              }
              action={
                <Button
                  type="button"
                  variant="outline"
                  disabled={!loaded}
                  onClick={() => setAllowlistOpen(true)}
                >
                  <T>Manage</T>
                </Button>
              }
            />
          </SettingsList>
        </SettingsSection>
      ) : null}

      <FullModeConfirmDialog
        open={pendingFull}
        onOpenChange={setPendingFull}
        onConfirm={() => commitMode('full')}
        scope="default"
      />

      <AllowlistDialog
        open={allowlistOpen}
        onOpenChange={setAllowlistOpen}
        allowlist={allowlist}
        onAdd={addAllow}
        onRemove={removeAllow}
      />

      <SettingsSection id={GENERAL_ANCHOR.workspace} title={gt`Workspace`}>
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.newChat}
            label={gt`New chat opens`}
            description={gt`What the New chat button opens.`}
            control={
              <Select
                value={newChatMode}
                onValueChange={(value) => saveNewChatMode(value as NewChatMode)}
                items={newChatOptions}
              >
                <SelectTrigger
                  aria-label={gt`New chat opens`}
                  className={ROW_SELECT_TRIGGER}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="end" lang={language}>
                  {newChatOptions.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            }
          />
          <SettingsRow
            id={GENERAL_ANCHOR.tabLimit}
            label={gt`Tab limit`}
            description={gt`The most tabs you can have open.`}
            meta={gt`${plural(
              { count: tabLimit },
              {
                one: part`${{ count: tabLimit }} tab`,
                other: part`${{ count: tabLimit }} tabs`,
              },
            )}`}
            action={
              <Button
                variant="outline"
                nativeButton={false}
                render={<a href={TAB_LIMIT_CONFIG_HASH} />}
              >
                <T>Edit limit</T>
              </Button>
            }
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection id={GENERAL_ANCHOR.providers} title={gt`Providers`}>
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.setup}
            label={gt`Setup`}
            description={gt`Connect a provider, add a decision model or take the tour.`}
            action={
              <Button
                variant="outline"
                onClick={() => {
                  onClose?.()
                  requestOnboardingWizard()
                }}
              >
                <T>Run setup</T>
              </Button>
            }
          />
          <SettingsRow
            id={GENERAL_ANCHOR.modelProviders}
            label={gt`Model providers`}
            description={gt`API keys and endpoints live in LLM Router.`}
            action={
              <Button
                variant="outline"
                nativeButton={false}
                render={<a href={HARNESS_CONFIG_HASH} />}
              >
                <T>Open LLM Router</T>
                <ArrowUpRight data-icon="inline-end" />
              </Button>
            }
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        id={GENERAL_ANCHOR.filesystem}
        title={gt`Filesystem access`}
        description={gt`Chats can always use their own folder. Other folders need access.`}
      >
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.permanentRoots}
            label={gt`Shared folders`}
            description={gt`Folders every chat can use.`}
            action={
              <Button
                variant="outline"
                nativeButton={false}
                render={<a href={SHELL_CONFIG_HASH} />}
              >
                <T>Open IDE</T>
                <ArrowUpRight data-icon="inline-end" />
              </Button>
            }
          />
        </SettingsList>
      </SettingsSection>
    </SettingsPageBody>
  )
}
