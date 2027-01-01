import { ArrowUpRight } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { AutocompactDialog } from '@/components/chat/AutocompactDialog'
import { ClaudeAccountsDialog } from '@/components/chat/ClaudeAccountsDialog'
import { FullModeConfirmDialog } from '@/components/permissions/FullModeConfirmDialog'
import { FunctionAllowlistTree } from '@/components/permissions/FunctionAllowlistTree'
import { SaveNotices } from '@/components/permissions/SaveNotices'
import { ProjectDialog } from '@/components/projects/ProjectDialog'
import { ProjectDot } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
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
import { useFunctionsCatalog } from '@/hooks/use-functions-catalog'
import { hashForWorkersConfiguration } from '@/hooks/use-hash-route'
import { useTabLimit } from '@/hooks/use-tab-limit'
import type { ThemePreference } from '@/hooks/use-theme'
import {
  SETTINGS_TITLE as AUTOCOMPACT_TITLE,
  settingsRowText as autocompactRowText,
} from '@/lib/autocompact'
import { getDefaultBackend } from '@/lib/backend'
import {
  autoAllowSeedFromRules,
  loadStoredDefaults,
  reasonOf,
  saveApprovalGateDefaults,
} from '@/lib/backend/approval-gate-config'
import { watchApprovalGateEntry } from '@/lib/backend/approval-gate-watch'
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
import { filterAllowlistCandidates } from '@/lib/permissions/allowlist-filter'
import { noteSave } from '@/lib/save-notices'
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
import { DateTimeRows } from './DateTimeRows'
import { GateListRows } from './GateListRows'
import { HarnessesSection } from './HarnessesSection'
import { SkipPermissionsRow } from './SkipPermissionsRow'
import { TerminalSessionsRow } from './TerminalSessionsRow'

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

const THEME_OPTIONS: { value: ThemePreference; label: string }[] = [
  { value: 'light', label: 'Light' },
  { value: 'system', label: 'System' },
  { value: 'dark', label: 'Dark' },
]

const NEW_CHAT_MODE_OPTIONS: { value: NewChatMode; label: string }[] = [
  { value: 'page', label: 'Blank chat' },
  { value: 'dialog', label: 'Quick dialog' },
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

const PERMISSION_MODE_OPTIONS: { value: PermissionMode; label: string }[] = [
  { value: 'manual', label: 'Manual' },
  { value: 'auto', label: 'Auto' },
  { value: 'full', label: 'Full' },
]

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

  // Deployment defaults from the approval-gate configuration entry (single source).
  const [defaultMode, setDefaultMode] = useState<PermissionMode>('manual')
  const [allowlist, setAllowlist] = useState<string[]>([])
  // True only once the saved defaults are in hand. Until then (and after a
  // failed load) the mode and allowlist stay read-only: a write made against
  // the placeholders would replace the real allowlist with an empty one.
  const [loaded, setLoaded] = useState(false)
  const [loadError, setLoadError] = useState<string | null>(null)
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

  // Clicks made while a save runs go together in the next one, and only the
  // last save's answer sets the page.
  const unsaved = useRef<{ mode: PermissionMode; list: string[] } | null>(null)
  const saving = useRef(false)

  const loadDefaults = useCallback(async () => {
    setLoadError(null)
    try {
      const stored = await loadStoredDefaults()
      // A click made meanwhile is newer than this.
      if (saving.current) return
      setDefaultMode(stored.defaultMode)
      setAllowlist(stored.allowlist)
      setLoaded(true)
    } catch (error) {
      if (saving.current) return
      setLoaded(false)
      setLoadError(reasonOf(error))
    }
  }, [])

  useEffect(() => {
    if (!approvalGateAvailable) return
    void loadDefaults()
    return watchApprovalGateEntry(() => void loadDefaults())
  }, [approvalGateAvailable, loadDefaults])

  const persistDefaults = useCallback(
    async (mode: PermissionMode, list: string[]) => {
      unsaved.current = { mode, list }
      if (saving.current) return
      saving.current = true
      while (unsaved.current) {
        const now = unsaved.current
        unsaved.current = null
        const result = await saveApprovalGateDefaults(now.mode, now.list)
        noteSave(result, 'the default mode and allowlist')
        if (unsaved.current) continue
        if (result.view) {
          setDefaultMode(result.view.default_mode)
          setAllowlist(autoAllowSeedFromRules(result.view.rules))
        } else {
          setLoaded(false)
          setLoadError(result.notSaved)
        }
      }
      saving.current = false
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

  const allowlistSet = useMemo(() => new Set(allowlist), [allowlist])

  const { functionEntries } = useFunctionsCatalog(getDefaultBackend().id)
  const allowlistCandidates = useMemo(
    () => filterAllowlistCandidates(functionEntries),
    [functionEntries],
  )
  const [allowlistOpen, setAllowlistOpen] = useState(false)
  // Neither comes back by itself, under somebody's next key, once the
  // settings are known again.
  if (!loaded && (pendingFull || allowlistOpen)) {
    setPendingFull(false)
    setAllowlistOpen(false)
  }

  return (
    <SettingsPageBody>
      <SettingsSection id={GENERAL_ANCHOR.appearance} title="Appearance">
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.theme}
            label="Interface theme"
            description="System matches your device."
            control={
              <Select
                value={theme}
                onValueChange={(value) =>
                  onThemeChange(value as ThemePreference)
                }
                items={THEME_OPTIONS}
              >
                <SelectTrigger
                  aria-label="Interface theme"
                  className={ROW_SELECT_TRIGGER}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="end">
                  {THEME_OPTIONS.map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            }
          />
          <DateTimeRows />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        id={GENERAL_ANCHOR.notifications}
        title="Notifications"
        description="Sounds only. No browser permission needed."
      >
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.completionBell}
            label="Completion bell"
            description="Rings when a chat finishes. Errors use a different tone."
            layout="inline"
            control={
              <Switch
                aria-label="Completion bell"
                checked={completionBellEnabled}
                onCheckedChange={handleCompletionBellChange}
              />
            }
          />
          <SettingsRow
            id={GENERAL_ANCHOR.uiSounds}
            label="Interface sounds"
            description="Soft sounds when you open or switch models."
            layout="inline"
            control={
              <Switch
                aria-label="Interface sounds"
                checked={uiSoundsEnabled}
                onCheckedChange={handleUiSoundsChange}
              />
            }
          />
          <SettingsRow
            id={GENERAL_ANCHOR.soundCheck}
            label="Sound check"
            description="Play the bell to test your sound."
            action={
              <Button
                type="button"
                variant="outline"
                onClick={() => void playCompletionBell('completed', true)}
              >
                Test bell
              </Button>
            }
          />
        </SettingsList>
      </SettingsSection>

      <HarnessesSection onClose={onClose} />

      <SettingsSection id={GENERAL_ANCHOR.chat} title="Chat">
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
              label="Projects"
              description="Group folders and the chats started in them."
              layout="stacked"
              control={
                <ul className="flex w-full flex-col gap-0.5">
                  {chatProjects.projects.map((project) => (
                    <li key={project.id}>
                      <Pressable
                        onClick={() => setProjectDialog({ project })}
                        aria-label={`Edit project ${project.name}`}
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
                      New project
                    </Button>
                  </li>
                </ul>
              }
            />
          ) : null}
          {chatCaps.harnessRetry ? (
            <SettingsRow
              id={GENERAL_ANCHOR.claudeAccounts}
              label={SCREEN_TITLE}
              description="Sign in, and pick an account per project."
              action={
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => setClaudeAccountsOpen(true)}
                >
                  Open
                </Button>
              }
            />
          ) : null}
          {/* Beside the accounts: Claude Code's other setting
              (claude-code-skip-permissions §5). */}
          <SkipPermissionsRow />
          <TerminalSessionsRow />
          {chatCaps.autocompact && chatCaps.chatSettings ? (
            <SettingsRow
              id={GENERAL_ANCHOR.autocompact}
              label={AUTOCOMPACT_TITLE}
              description={autocompactRowText(
                chatSettings.loaded ? chatSettings.autocompact : undefined,
              )}
              action={
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => setAutocompactOpen(true)}
                >
                  Open
                </Button>
              }
            />
          ) : null}
          {chatCaps.chatSettings && chatCaps.setDescription ? (
            <SettingsRow
              id={GENERAL_ANCHOR.sessionDescriptions}
              label="Session descriptions"
              description={
                descriptionsError ??
                'A one-line summary on each chat. Ones you edit stay yours.'
              }
              control={
                <span className="flex items-center gap-3 text-sm text-ink">
                  <label
                    htmlFor={`${GENERAL_ANCHOR.sessionDescriptions}-switch`}
                  >
                    Agents keep descriptions up to date
                  </label>
                  <Switch
                    id={`${GENERAL_ANCHOR.sessionDescriptions}-switch`}
                    aria-label="Agents keep descriptions up to date"
                    checked={chatSettings.agentWrites}
                    onCheckedChange={(checked) => {
                      setDescriptionsError(null)
                      void chatSettings
                        .setAgentWrites(checked === true)
                        .catch((err: unknown) =>
                          setDescriptionsError(
                            `Not saved: ${err instanceof Error ? err.message : String(err)}`,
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
            label="Send messages with"
            description={
              sendKey === 'enter'
                ? 'Enter sends; Shift + Enter adds a new line.'
                : `${sendKeyOptions.find((option) => option.value === sendKey)?.label} sends; Enter adds a new line.`
            }
            control={
              <Select
                value={sendKey}
                onValueChange={(value) => saveSendKey(value as SendKey)}
                items={sendKeyOptions}
              >
                <SelectTrigger
                  aria-label="Send messages with"
                  className={ROW_SELECT_TRIGGER}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="end">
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
          title="Permissions"
          description="The default mode and the allowlist apply to new chats: a chat with settings of its own keeps those. The other lists count in every chat."
        >
          <SettingsList>
            <SettingsRow
              id={GENERAL_ANCHOR.defaultMode}
              label="Default mode"
              description="Manual asks unless one of your rules allows the call. Auto also runs allowlisted functions. Both ask when a function's worker wants a person. Full still asks about what you list under Always ask me."
              meta={
                loaded ? null : loadError ? (
                  <span role="alert" className="text-destructive">
                    Not loaded: {loadError}
                  </span>
                ) : (
                  'Loading'
                )
              }
              control={
                loaded ? (
                  <Select
                    value={defaultMode}
                    onValueChange={(value) =>
                      handleModeChange(value as PermissionMode)
                    }
                    items={PERMISSION_MODE_OPTIONS}
                  >
                    <SelectTrigger
                      aria-label="Default permission mode"
                      className={ROW_SELECT_TRIGGER}
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent align="end">
                      {PERMISSION_MODE_OPTIONS.map((option) => (
                        <SelectItem key={option.value} value={option.value}>
                          {option.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                ) : loadError ? (
                  <Button
                    type="button"
                    variant="outline"
                    onClick={() => void loadDefaults()}
                  >
                    Try again
                  </Button>
                ) : null
              }
            />
            {/* Always on view: a chat switched to Auto from its composer
                runs this list too, whatever the default mode is. */}
            <SettingsRow
              id={GENERAL_ANCHOR.allowlist}
              label="Auto-mode allowlist"
              description="Functions Auto mode runs without asking."
              meta={
                !loaded
                  ? loadError
                    ? 'Not loaded'
                    : 'Loading'
                  : allowlist.length === 0
                    ? 'No functions selected'
                    : `${allowlist.length} function${allowlist.length === 1 ? '' : 's'} selected`
              }
              action={
                <Button
                  type="button"
                  variant="outline"
                  disabled={!loaded}
                  onClick={() => setAllowlistOpen(true)}
                >
                  Manage
                </Button>
              }
            />
            <GateListRows functions={functionEntries} />
          </SettingsList>
        </SettingsSection>
      ) : null}

      <FullModeConfirmDialog
        open={pendingFull}
        onOpenChange={setPendingFull}
        onConfirm={() => commitMode('full')}
        scope="default"
      />

      <Dialog open={allowlistOpen} onOpenChange={setAllowlistOpen}>
        <DialogContent className="flex max-h-[80dvh] flex-col overflow-hidden [--dialog-max-width:36rem]">
          <DialogHeader>
            <DialogTitle>Auto-mode allowlist</DialogTitle>
            <DialogDescription>
              Auto mode runs these without asking, in new chats and every
              namespace.
            </DialogDescription>
          </DialogHeader>
          <div className="min-h-70 flex-1 overflow-y-auto overscroll-contain rounded-xl border border-border p-2">
            <FunctionAllowlistTree
              functions={allowlistCandidates}
              allowlist={allowlistSet}
              onAdd={addAllow}
              onRemove={removeAllow}
              emptyHint="Functions are still loading."
            />
          </div>
          <SaveNotices />
          <DialogFooter>
            <Button type="button" onClick={() => setAllowlistOpen(false)}>
              Done
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <SettingsSection id={GENERAL_ANCHOR.workspace} title="Workspace">
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.newChat}
            label="New chat opens"
            description="What the New chat button opens."
            control={
              <Select
                value={newChatMode}
                onValueChange={(value) => saveNewChatMode(value as NewChatMode)}
                items={NEW_CHAT_MODE_OPTIONS}
              >
                <SelectTrigger
                  aria-label="New chat opens"
                  className={ROW_SELECT_TRIGGER}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="end">
                  {NEW_CHAT_MODE_OPTIONS.map((option) => (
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
            label="Tab limit"
            description="The most tabs you can have open."
            meta={`${tabLimit} ${tabLimit === 1 ? 'tab' : 'tabs'}`}
            action={
              <Button
                variant="outline"
                nativeButton={false}
                render={<a href={TAB_LIMIT_CONFIG_HASH} />}
              >
                Edit limit
              </Button>
            }
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection id={GENERAL_ANCHOR.providers} title="Providers">
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.setup}
            label="Setup"
            description="Connect a provider, add a decision model or take the tour."
            action={
              <Button
                variant="outline"
                onClick={() => {
                  onClose?.()
                  requestOnboardingWizard()
                }}
              >
                Run setup
              </Button>
            }
          />
          <SettingsRow
            id={GENERAL_ANCHOR.modelProviders}
            label="Model providers"
            description="API keys and endpoints live in LLM Router."
            action={
              <Button
                variant="outline"
                nativeButton={false}
                render={<a href={HARNESS_CONFIG_HASH} />}
              >
                Open LLM Router
                <ArrowUpRight data-icon="inline-end" />
              </Button>
            }
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        id={GENERAL_ANCHOR.filesystem}
        title="Filesystem access"
        description="Chats can always use their own folder. Other folders need access."
      >
        <SettingsList>
          <SettingsRow
            id={GENERAL_ANCHOR.permanentRoots}
            label="Shared folders"
            description="Folders every chat can use."
            action={
              <Button
                variant="outline"
                nativeButton={false}
                render={<a href={SHELL_CONFIG_HASH} />}
              >
                Open IDE
                <ArrowUpRight data-icon="inline-end" />
              </Button>
            }
          />
        </SettingsList>
      </SettingsSection>
    </SettingsPageBody>
  )
}
