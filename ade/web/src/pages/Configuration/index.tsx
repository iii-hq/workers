import {
  BookOpen,
  Bot,
  Box,
  Braces,
  Brain,
  BrainCircuit,
  Cable,
  Clock3,
  Code2,
  Database,
  FilePenLine,
  FileText,
  FolderTree,
  GitBranch,
  Globe2,
  HardDrive,
  KeyRound,
  LayoutTemplate,
  ListTodo,
  type LucideIcon,
  Mail,
  MessagesSquare,
  Monitor,
  Network,
  Palette,
  Radio,
  Route,
  ScanSearch,
  Send,
  Settings2,
  ShieldCheck,
  Sparkles,
  SquareTerminal,
  Webhook,
  Workflow,
} from '@iii-workers/icons'
import { MotionConfig } from 'motion/react'
import { useCallback, useEffect, useMemo } from 'react'
import { Skeleton } from '@/components/ui/Skeleton'
import { useContainerNarrow } from '@/hooks/use-container-narrow'
import {
  ENGINES_SETTINGS_HASH,
  hashForWorkersConfiguration,
  replaceHash,
  useWorkersConfigurationRoute,
} from '@/hooks/use-hash-route'
import { useSkipPermissions } from '@/hooks/use-skip-permissions'
import type { ThemePreference } from '@/hooks/use-theme'
import { getDefaultBackend } from '@/lib/backend'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import {
  configurationFormFamily,
  resolveConfigurationFamily,
} from '@/lib/configuration-family'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { NEUTRAL_SURFACE } from '@/lib/neutral-surface'
import { useTerminalSessions } from '@/lib/terminal-sessions'
import {
  useExtConfigForms,
  useUiAssetsStatus,
  useWorkerPagesOff,
  WORKER_PAGES_OFF,
} from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import { SettingsPageTransition } from './components/motion'
import { SettingsPageHeader } from './components/primitives'
import {
  ENGINES_SEARCH_ID,
  GENERAL_SEARCH_ID,
  type SettingsNavEntry,
  SettingsNavigation,
} from './components/SettingsNavigation'
import { isOperatorConfiguration } from './lib/configuration-catalog'
import {
  ENGINE_FIELDS,
  generalSearchFields,
} from './lib/general-settings-index'
import { revealGeneralRow } from './lib/reveal-general-row'
import {
  buildSettingsSearchIndex,
  type SettingsSearchDoc,
  type SettingsSearchField,
  schemaSearchFields,
  sharedIdPrefixes,
  stripIdPrefix,
} from './lib/settings-search'
import { ConsoleSettingsTab } from './tabs/ConsoleSettingsTab'
import { EnginesTab } from './tabs/EnginesTab'
import type { ConfigurationSchemaView } from './tabs/WorkersTab/api'
import { EditorEmptyState } from './tabs/WorkersTab/EmptyState'
import {
  useConfigurationsList,
  useWorkerRegistryReactivity,
} from './tabs/WorkersTab/hooks'
import { WorkerEditor } from './tabs/WorkersTab/WorkerEditor'

const NARROW_BELOW = 720

const CONFIGURATION_ICONS: Record<string, LucideIcon> = {
  a2ui: LayoutTemplate,
  'approval-gate': ShieldCheck,
  bridge: Cable,
  browser: Globe2,
  canvas: Palette,
  'claude-code': Bot,
  'code-runner': Code2,
  codex: Bot,
  computer: Monitor,
  console: Settings2,
  'context-manager': BrainCircuit,
  cron: Clock3,
  cursor: Bot,
  database: Database,
  devin: Bot,
  document: FileText,
  editor: FilePenLine,
  email: Mail,
  fp: Workflow,
  github: GitBranch,
  grok: Bot,
  harness: Network,
  http: Webhook,
  ide: SquareTerminal,
  'iii-directory': FolderTree,
  'llm-router': Route,
  memory: Brain,
  'memory-consolidate': BrainCircuit,
  opencode: Bot,
  openwiki: BookOpen,
  pdf: FileText,
  pi: Bot,
  'provider-xai': Sparkles,
  pubsub: Radio,
  queue: ListTodo,
  'rbac-proxy': KeyRound,
  'sandbox-code-runner': Code2,
  'security-scan': ScanSearch,
  'session-manager': MessagesSquare,
  shell: SquareTerminal,
  slack: MessagesSquare,
  state: Braces,
  storage: HardDrive,
  tailscale: Network,
  'telegram-bot': Send,
  vscode: Code2,
  web: Globe2,
  workflow: Workflow,
  worktree: GitBranch,
}

/** Stable operator-facing names. Registration metadata remains useful for the
 * description, but several workers historically reused generic names such as
 * "Console"; the settings catalog should never present indistinguishable
 * navigation rows. */
const CONFIGURATION_NAMES: Record<string, string> = {
  a2ui: 'A2UI',
  'approval-gate': 'Approval Gate',
  bridge: 'Bridge',
  browser: 'Browser',
  canvas: 'Canvas',
  'claude-code': 'Claude Code',
  'code-runner': 'Code Runner',
  codex: 'Codex',
  computer: 'Computer',
  console: 'ADE',
  'context-manager': 'Context Manager',
  cron: 'Cron',
  cursor: 'Cursor',
  database: 'Database',
  devin: 'Devin',
  document: 'Document',
  editor: 'Editor',
  email: 'Email',
  fp: 'FP',
  github: 'GitHub',
  grok: 'Grok',
  harness: 'Harness',
  http: 'HTTP',
  ide: 'IDE',
  'iii-directory': 'III Directory',
  'llm-router': 'LLM Router',
  memory: 'Memory',
  'memory-consolidate': 'Memory Consolidation',
  opencode: 'OpenCode',
  openwiki: 'OpenWiki',
  pdf: 'PDF',
  pi: 'Pi',
  'provider-xai': 'xAI Provider',
  pubsub: 'Pub/Sub',
  queue: 'Queue',
  'rbac-proxy': 'RBAC Proxy',
  'sandbox-code-runner': 'Sandbox Code Runner',
  'security-scan': 'Security Scan',
  'session-manager': 'Session Manager',
  shell: 'IDE',
  slack: 'Slack',
  state: 'State',
  storage: 'Storage',
  tailscale: 'Tailscale',
  'telegram-bot': 'Telegram Bot',
  vscode: 'VS Code',
  web: 'Web',
  workflow: 'Workflow',
  worktree: 'Worktree',
}

interface ConfigurationProps {
  /** Only the workspace can reveal another pane behind Settings. */
  hasWorkspace?: boolean
  theme: ThemePreference
  onThemeChange: (next: ThemePreference) => void
  onDirtyChange: (dirty: boolean) => void
  tryNavigate: (action: () => void) => boolean
  /** Close the hosting dialog; drawn in the content header (and the sidebar
   * when it is the whole dialog). */
  onClose?: () => void
}

/**
 * One settings workspace for console preferences and every registered worker.
 * Selection is URL-owned so global links and worker pane actions can land on a
 * precise form. The sidebar collapses to a drill-in menu when the dialog is
 * narrow; the route remains the source of truth in both layouts.
 */
export function Configuration({
  hasWorkspace,
  theme,
  onThemeChange,
  onDirtyChange,
  tryNavigate,
  onClose,
}: ConfigurationProps) {
  const [route, navigateWorker] = useWorkersConfigurationRoute()
  const configurationsQuery = useConfigurationsList()
  const configForms = useExtConfigForms()
  const uiAssetsStatus = useUiAssetsStatus()
  const pagesOff = useWorkerPagesOff()
  useWorkerRegistryReactivity()

  const configFormIds = useMemo(
    () => new Set(configForms.map((form) => form.configurationId)),
    [configForms],
  )
  // A form makes an entry editable. The configuration registry owns the list.
  const hasForm = useCallback(
    (entry: ConfigurationSchemaView) =>
      configFormIds.has(entry.id) ||
      configFormIds.has(configurationFormFamily(entry)),
    [configFormIds],
  )
  const entries = useMemo(
    () =>
      (configurationsQuery.data ?? [])
        .filter(isOperatorConfiguration)
        .sort((left, right) =>
          configurationName(left).localeCompare(configurationName(right)),
        ),
    [configurationsQuery.data],
  )
  const settingsLoading =
    configurationsQuery.isLoading || uiAssetsStatus === 'loading'
  // A worker page asks for its settings by form family (`voice`), but a
  // compose stack registers the entry under its own name (`hangzhou-voice`,
  // `metadata.ui_form: "voice"`). Resolve a family to the one live entry
  // that owns it, the way the pane header's settings action does; several
  // instances stay unresolved rather than editing an arbitrary one.
  // The family resolves against every live entry, not only those whose form
  // has loaded: a second instance still loading its form must keep the
  // family ambiguous instead of letting the first one win.
  const selectedId = useMemo(() => {
    const requested = route.configurationId
    if (!requested) return null
    if (entries.some((entry) => entry.id === requested)) return requested
    const resolution = resolveConfigurationFamily(requested, entries)
    return resolution.kind === 'resolved' ? resolution.id : null
  }, [route.configurationId, entries])
  const selectedEntry = selectedId
    ? (entries.find((entry) => entry.id === selectedId) ?? null)
    : null
  // Then name the entry in the URL, in place: the sidebar marks it, and Back
  // never lands on the family link only to be sent forward again.
  // Only from a settled list: cached data shown during a refetch could name
  // one instance before the fresh list reveals a second, and once the hash
  // holds an instance id the family route cannot come back.
  const listSettled =
    !configurationsQuery.isFetching && uiAssetsStatus !== 'loading'
  useEffect(() => {
    if (!listSettled) return
    if (!selectedId || selectedId === route.configurationId) return
    replaceHash(hashForWorkersConfiguration(selectedId, route.fieldPath))
    navigateWorker(selectedId, route.fieldPath)
  }, [
    listSettled,
    selectedId,
    route.configurationId,
    route.fieldPath,
    navigateWorker,
  ])
  const [rootRef, narrow] = useContainerNarrow(NARROW_BELOW)

  const workerMenuOpen = route.open && route.configurationId === null
  const showNavigation = !narrow || workerMenuOpen
  const showContent = !narrow || !workerMenuOpen

  // The demo has no engine to list.
  const hasEngines = getDefaultBackend().id === 'real'
  const enginesOpen = hasEngines && route.engines === true
  const generalOpen = !route.open && !enginesOpen

  const selectGeneral = () => {
    if (generalOpen) return
    tryNavigate(() => {
      window.location.hash = '#/configuration'
    })
  }
  const selectEngines = useCallback(() => {
    if (enginesOpen) return
    tryNavigate(() => {
      window.location.hash = ENGINES_SETTINGS_HASH
    })
  }, [enginesOpen, tryNavigate])
  const selectWorker = (configurationId: string) => {
    if (configurationId === route.configurationId) return
    tryNavigate(() => navigateWorker(configurationId))
  }
  const showMobileNavigation = () => {
    tryNavigate(() => navigateWorker(null))
  }

  const navEntries = useMemo<SettingsNavEntry[]>(
    () =>
      entries.map((entry) => ({
        id: entry.id,
        label: configurationName(entry),
        description: entry.description || entry.id,
        icon: iconForConfiguration(entry),
      })),
    [entries],
  )

  // Only index fields when a form can open them. General includes
  // Permissions only while the approval-gate worker is connected
  // (outside the provider, as in Storybook, it counts as connected).
  const conversations = useConversationsCtxOptional()
  const approvalGateAvailable = conversations
    ? conversations.approvalGateAvailable
    : true
  // Chat › Projects and Session descriptions render on engines that have them.
  const chatCaps = useChatCapabilities(getDefaultBackend().id === 'real')
  const skipPermissions = useSkipPermissions(
    getDefaultBackend().id === 'real',
  ).visible
  const terminalSessions = useTerminalSessions().ask !== null
  const chatSearch = useMemo(
    () => ({
      projects: chatCaps.projects,
      descriptions: chatCaps.chatSettings && chatCaps.setDescription,
      claudeAccounts: chatCaps.harnessRetry,
      skipPermissions,
      autocompact: chatCaps.autocompact && chatCaps.chatSettings,
      harnesses: chatCaps.harnesses,
      terminalSessions,
    }),
    [
      chatCaps.projects,
      chatCaps.chatSettings,
      chatCaps.setDescription,
      chatCaps.harnessRetry,
      skipPermissions,
      chatCaps.autocompact,
      chatCaps.harnesses,
      terminalSessions,
    ],
  )
  const searchIndex = useMemo(() => {
    const prefixes = sharedIdPrefixes(entries.map((entry) => entry.id))
    const docs: SettingsSearchDoc[] = [
      {
        id: GENERAL_SEARCH_ID,
        name: 'General',
        aliases: ['preferences'],
        description:
          'ADE appearance, permissions, providers, and filesystem access.',
        fields: generalSearchFields(approvalGateAvailable, chatSearch),
      },
      ...(hasEngines
        ? [
            {
              id: ENGINES_SEARCH_ID,
              name: 'Engines',
              aliases: ['environments', 'machines', 'servers'],
              description: 'The engines this browser knows.',
              fields: ENGINE_FIELDS,
            },
          ]
        : []),
      ...entries.map((entry) => ({
        id: entry.id,
        name: configurationSearchName(entry),
        aliases: [
          configurationFormFamily(entry),
          stripIdPrefix(entry.id, prefixes),
        ],
        description: entry.description,
        fields: hasForm(entry) ? schemaSearchFields(entry.schema) : [],
      })),
    ]
    return buildSettingsSearchIndex(docs)
  }, [entries, hasForm, approvalGateAvailable, chatSearch, hasEngines])

  const selectSearchResult = useCallback(
    (docId: string, field?: SettingsSearchField) => {
      if (docId === ENGINES_SEARCH_ID) {
        selectEngines()
        return
      }
      if (docId === GENERAL_SEARCH_ID) {
        const anchors = [field?.anchor, field?.fallbackAnchor].filter(
          (anchor): anchor is string => Boolean(anchor),
        )
        if (generalOpen) {
          revealGeneralRow(anchors)
          return
        }
        tryNavigate(() => {
          window.location.hash = '#/configuration'
          revealGeneralRow(anchors)
        })
        return
      }
      const path = field?.path ?? []
      // The same editor stays mounted: only the linked field changes, so
      // there is no draft to guard.
      if (docId === route.configurationId) {
        navigateWorker(docId, path)
        return
      }
      tryNavigate(() => navigateWorker(docId, path))
    },
    [
      generalOpen,
      selectEngines,
      route.configurationId,
      tryNavigate,
      navigateWorker,
    ],
  )

  const paneKey = enginesOpen
    ? 'engines'
    : !route.open
      ? 'general'
      : settingsLoading
        ? 'loading'
        : configurationsQuery.isError
          ? 'error'
          : (route.configurationId ?? 'none')

  return (
    <MotionConfig reducedMotion="user">
      <div
        ref={rootRef}
        className={cn(
          NEUTRAL_SURFACE,
          'configuration-surface flex min-h-0 min-w-0 flex-1 bg-card font-inter text-sm text-foreground antialiased',
          // A neutral focus stroke: the console's light accent ring is burnt
          // orange, which the neutral settings page has no other use for.
        )}
      >
        {showNavigation ? (
          <SettingsNavigation
            entries={navEntries}
            generalSelected={generalOpen}
            enginesSelected={enginesOpen}
            selectedId={route.configurationId}
            onSelectGeneral={selectGeneral}
            onSelectEngines={hasEngines ? selectEngines : undefined}
            onSelectWorker={selectWorker}
            searchIndex={searchIndex}
            onSelectResult={selectSearchResult}
            isLoading={settingsLoading}
            isError={configurationsQuery.isError}
            errorMessage={(configurationsQuery.error as Error | null)?.message}
            narrow={narrow}
            onClose={onClose}
          />
        ) : null}

        {showContent ? (
          <main
            // The dialog parks its initial focus here, so opening settings
            // paints no focus ring; Tab moves on to the first control.
            data-settings-focus-root
            tabIndex={-1}
            className="@container flex min-h-0 min-w-0 flex-1 flex-col outline-none"
            aria-label={
              route.configurationId
                ? `${route.configurationId} settings`
                : enginesOpen
                  ? 'Engines'
                  : 'General settings'
            }
          >
            <SettingsPageTransition pageKey={paneKey}>
              {enginesOpen ? (
                <div className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain">
                  <SettingsPageHeader
                    title="Engines"
                    description="Each engine keeps its own chats, projects and traces."
                    onBack={narrow ? showMobileNavigation : undefined}
                  />
                  <EnginesTab onClose={onClose} />
                </div>
              ) : !route.open ? (
                <div className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain">
                  <SettingsPageHeader
                    title="General"
                    description="Appearance, chat, permissions and providers."
                    onBack={narrow ? showMobileNavigation : undefined}
                  />
                  <ConsoleSettingsTab
                    theme={theme}
                    onThemeChange={onThemeChange}
                    onClose={onClose}
                  />
                </div>
              ) : settingsLoading ? (
                <ConfigurationLoading
                  onBack={narrow ? showMobileNavigation : undefined}
                />
              ) : configurationsQuery.isError ? (
                <ConfigurationUnavailable
                  onBack={narrow ? showMobileNavigation : undefined}
                  headerTitle="Worker settings"
                  title="Could not load worker settings"
                  description={
                    (configurationsQuery.error as Error | null)?.message ??
                    'The configuration worker did not return the registered workers.'
                  }
                />
              ) : selectedEntry && !hasForm(selectedEntry) ? (
                <ConfigurationUnavailable
                  onBack={narrow ? showMobileNavigation : undefined}
                  headerTitle={configurationName(selectedEntry)}
                  headerDescription={selectedEntry.description}
                  title={
                    uiAssetsStatus === 'unavailable'
                      ? 'Worker interfaces unavailable'
                      : pagesOff
                        ? WORKER_PAGES_OFF.title
                        : 'No settings form'
                  }
                  description={
                    uiAssetsStatus === 'unavailable'
                      ? 'Check that worker interfaces are enabled in the ADE, then reload the page.'
                      : pagesOff
                        ? WORKER_PAGES_OFF.description
                        : 'This configuration is registered, but no form is available to edit it in Settings.'
                  }
                />
              ) : selectedEntry ? (
                <WorkerEditor
                  key={selectedEntry.id}
                  entry={selectedEntry}
                  onDirtyChange={onDirtyChange}
                  requestCloseSettings={hasWorkspace ? onClose : undefined}
                  onBack={narrow ? showMobileNavigation : undefined}
                />
              ) : route.configurationId ? (
                <ConfigurationUnavailable
                  onBack={narrow ? showMobileNavigation : undefined}
                  headerTitle={configurationName({
                    id: route.configurationId,
                    name: route.configurationId,
                  })}
                  title="Worker settings unavailable"
                  description={`No configurable worker named “${route.configurationId}” is available. Start or enable its worker, then try again.`}
                />
              ) : (
                <EditorEmptyState
                  title="Select a worker"
                  description="Choose a worker from the settings sidebar to view its configuration."
                />
              )}
            </SettingsPageTransition>
          </main>
        ) : null}
      </div>
    </MotionConfig>
  )
}

function ConfigurationLoading({ onBack }: { onBack?: () => void }) {
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain">
      <SettingsPageHeader
        title="Worker settings"
        description="Loading the registered configuration."
        onBack={onBack}
      />
      <div className="flex w-full max-w-190 flex-col gap-4 px-5 pt-6 @3xl:px-14">
        <Skeleton className="h-5 w-40" />
        <Skeleton className="h-9 w-full" />
        <Skeleton className="h-9 w-full" />
      </div>
    </div>
  )
}

function ConfigurationUnavailable({
  headerTitle,
  headerDescription = 'Configuration is temporarily unavailable.',
  title,
  description,
  onBack,
}: {
  headerTitle: string
  headerDescription?: string
  title: string
  description: string
  onBack?: () => void
}) {
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain">
      <SettingsPageHeader
        title={headerTitle}
        description={headerDescription}
        onBack={onBack}
      />
      <EditorEmptyState title={title} description={description} />
    </div>
  )
}

function iconForConfiguration(
  entry: Pick<ConfigurationSchemaView, 'id' | 'metadata'>,
): LucideIcon {
  return CONFIGURATION_ICONS[configurationFormFamily(entry)] ?? Box
}

/** The name search matches: the stable name, without the instance id. */
function configurationSearchName(
  entry: Pick<ConfigurationSchemaView, 'id' | 'name' | 'metadata'>,
): string {
  return (
    CONFIGURATION_NAMES[configurationFormFamily(entry)] ??
    (entry.name || entry.id)
  )
}

function configurationName(
  entry: Pick<ConfigurationSchemaView, 'id' | 'name' | 'metadata'>,
): string {
  const family = configurationFormFamily(entry)
  const stableName = CONFIGURATION_NAMES[family]
  if (!stableName) return entry.name || entry.id
  return entry.id === family ? stableName : `${stableName} · ${entry.id}`
}
