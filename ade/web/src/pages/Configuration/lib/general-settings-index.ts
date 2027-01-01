import type { SettingsSearchField } from './settings-search'

/**
 * What settings search knows about the General page. The anchors are the DOM
 * ids `ConsoleSettingsTab` puts on its sections and rows: a result scrolls to
 * its row, or to the row's section while the row is hidden (the allowlist
 * row only shows in Auto mode). Keep this list in step with that page.
 */
export const GENERAL_ANCHOR = {
  appearance: 'settings-general-appearance',
  theme: 'settings-general-theme',
  date: 'settings-general-date',
  clock: 'settings-general-clock',
  repositories: 'settings-general-repositories',
  agentCredits: 'settings-general-agent-credits',
  mergeMethod: 'settings-general-merge-method',
  diffs: 'settings-general-diffs',
  diffLayout: 'settings-general-diff-layout',
  diffColors: 'settings-general-diff-colors',
  diffWhitespace: 'settings-general-diff-whitespace',
  diffFiles: 'settings-general-diff-files',
  notifications: 'settings-general-notifications',
  completionBell: 'settings-general-completion-bell',
  uiSounds: 'settings-general-ui-sounds',
  soundCheck: 'settings-general-sound-check',
  chat: 'settings-general-chat',
  sendKey: 'settings-general-send-key',
  openItems: 'settings-general-open-items',
  projects: 'settings-general-projects',
  sessionDescriptions: 'settings-general-session-descriptions',
  claudeAccounts: 'settings-general-claude-accounts',
  skipPermissions: 'settings-general-skip-permissions',
  terminalSessions: 'settings-general-terminal-sessions',
  autocompact: 'settings-general-autocompact',
  harnesses: 'settings-general-harnesses',
  harnessDefault: 'settings-general-harness-default',
  permissions: 'settings-general-permissions',
  defaultMode: 'settings-general-default-mode',
  allowlist: 'settings-general-allowlist',
  workspace: 'settings-general-workspace',
  newChat: 'settings-general-new-chat',
  tabLimit: 'settings-general-tab-limit',
  providers: 'settings-general-providers',
  setup: 'settings-general-setup',
  modelProviders: 'settings-general-model-providers',
  filesystem: 'settings-general-filesystem',
  permanentRoots: 'settings-general-permanent-roots',
} as const

const A = GENERAL_ANCHOR

const BASE_FIELDS: SettingsSearchField[] = [
  {
    key: 'appearance',
    label: 'Appearance',
    trail: [],
    anchor: A.appearance,
  },
  {
    key: 'theme',
    label: 'Interface theme',
    trail: ['Appearance'],
    description: 'System matches your device.',
    keywords: ['light', 'dark', 'system', 'color scheme', 'mode'],
    anchor: A.theme,
  },
  {
    key: 'date',
    label: 'Date format',
    trail: ['Appearance'],
    keywords: ['day', 'month', 'year', 'system', 'dd.mm.yyyy', 'yyyy-mm-dd'],
    anchor: A.date,
  },
  {
    key: 'clock',
    label: 'Time format',
    trail: ['Appearance'],
    keywords: ['clock', '12-hour', '24-hour', 'AM', 'PM', 'system'],
    anchor: A.clock,
  },
  { key: 'diffs', label: 'Diffs', trail: [], anchor: A.diffs },
  {
    key: 'diff-layout',
    label: 'Diff layout',
    trail: ['Diffs'],
    description: 'Show diffs stacked or side by side.',
    keywords: ['split', 'stacked', 'unified', 'side by side', 'changes'],
    anchor: A.diffLayout,
  },
  {
    key: 'diff-colors',
    label: 'Diff colors',
    trail: ['Diffs'],
    description: 'Colors for added and removed lines, and for their counts.',
    keywords: ['colour', 'color blind', 'red', 'green', 'blue', 'orange'],
    anchor: A.diffColors,
  },
  {
    key: 'diff-whitespace',
    label: 'Hide whitespace changes',
    trail: ['Diffs'],
    keywords: ['spaces', 'tabs', 'indent', 'line ends', 'diff'],
    anchor: A.diffWhitespace,
  },
  {
    key: 'diff-files',
    label: 'Default diff file state',
    trail: ['Diffs'],
    description: 'Start with files expanded or collapsed.',
    keywords: ['fold', 'collapse', 'expand', 'open', 'closed', 'code'],
    anchor: A.diffFiles,
  },
  {
    key: 'notifications',
    label: 'Notifications',
    trail: [],
    anchor: A.notifications,
  },
  {
    key: 'completion-bell',
    label: 'Completion bell',
    trail: ['Notifications'],
    description: 'Rings when a chat finishes.',
    keywords: ['sound', 'audio', 'chime', 'tone', 'finished'],
    anchor: A.completionBell,
  },
  {
    key: 'ui-sounds',
    label: 'Interface sounds',
    trail: ['Notifications'],
    description: 'Soft sounds when you open or switch models.',
    keywords: ['sound', 'audio', 'click', 'effects', 'model switch'],
    anchor: A.uiSounds,
  },
  {
    key: 'sound-check',
    label: 'Sound check',
    trail: ['Notifications'],
    description: 'Play the bell to test your sound.',
    keywords: ['test bell', 'audio'],
    anchor: A.soundCheck,
  },
  {
    key: 'chat',
    label: 'Chat',
    trail: [],
    anchor: A.chat,
  },
  {
    key: 'send-key',
    label: 'Send messages with',
    trail: ['Chat'],
    description:
      'Enter, Cmd/Ctrl + Enter, Alt + Enter, or Shift + Enter sends; the others add a new line.',
    keywords: [
      'enter',
      'return',
      'shift',
      'cmd',
      'ctrl',
      'alt',
      'option',
      'submit',
      'newline',
      'new line',
      'keyboard',
      'composer',
    ],
    anchor: A.sendKey,
  },
  {
    key: 'open-items',
    label: 'Open pull requests and issues here',
    trail: ['Chat'],
    description: 'Beside the chat, instead of on the website.',
    keywords: ['pr', 'link', 'website', 'browser', 'tab'],
    anchor: A.openItems,
  },
]

/** Repositories, on a harness that keeps them. */
const REPOSITORY_FIELDS: SettingsSearchField[] = [
  {
    key: 'repositories',
    label: 'Repositories',
    trail: [],
    anchor: A.repositories,
  },
  {
    key: 'agent-credits',
    label: 'Remove agent credits when merging',
    trail: ['Repositories'],
    description:
      'What agents write about themselves, when you merge in the console.',
    keywords: ['co-author', 'claude', 'codex', 'squash', 'commit message'],
    anchor: A.agentCredits,
  },
  {
    key: 'merge-method',
    label: 'Default merge method',
    trail: ['Repositories'],
    description: 'What a pull request is merged with.',
    keywords: ['squash', 'rebase', 'pr'],
    anchor: A.mergeMethod,
  },
]

/** Chat › Projects, on an engine with chat projects (chat-projects §1.3.7). */
const PROJECT_FIELDS: SettingsSearchField[] = [
  {
    key: 'projects',
    label: 'Projects',
    trail: ['Chat'],
    description: 'Group folders and the chats started in them.',
    keywords: ['project', 'folders', 'group', 'new project', 'colour', 'color'],
    anchor: A.projects,
  },
]

/** Chat › Session descriptions, on a harness that still writes them. */
const DESCRIPTION_FIELDS: SettingsSearchField[] = [
  {
    key: 'session-descriptions',
    label: 'Session descriptions',
    trail: ['Chat'],
    description: 'Stop agents writing them; they are no longer shown.',
    keywords: [
      'description',
      'agent',
      'summary',
      'set-description',
      'up to date',
    ],
    anchor: A.sessionDescriptions,
  },
]

/** Chat › Claude Code accounts, on an engine with `harness::retry` (chat-projects §4.3.1). */
const CLAUDE_ACCOUNT_FIELDS: SettingsSearchField[] = [
  {
    key: 'claude-accounts',
    label: 'Claude Code accounts',
    trail: ['Chat'],
    description: 'Sign in, and pick an account per project.',
    keywords: [
      'claude code',
      'account',
      'usage',
      'limit',
      'global account',
      'tmux',
      'sign in',
    ],
    anchor: A.claudeAccounts,
  },
]

/**
 * Chat › Skip permission prompts, where the harness reports `claude_code` in
 * its chat settings and the engine has the `claude-code` harness
 * (claude-code-skip-permissions §5, D8).
 */
const SKIP_PERMISSION_FIELDS: SettingsSearchField[] = [
  {
    key: 'skip-permissions',
    label: 'Skip permission prompts',
    trail: ['Chat'],
    description: 'Claude Code edits files and runs commands without asking.',
    keywords: [
      'claude code',
      'permissions',
      'prompts',
      'ask',
      'approve',
      'bypass',
      'dangerously-skip-permissions',
      'yolo',
    ],
    anchor: A.skipPermissions,
  },
]

/** Chat › New Claude Code sessions, where provider-claude-code finds them. */
const TERMINAL_SESSION_FIELDS: SettingsSearchField[] = [
  {
    key: 'terminal-sessions',
    label: 'New Claude Code sessions',
    trail: ['Chat'],
    description:
      'When one starts in a terminal, ask whether to continue it here.',
    keywords: [
      'claude code',
      'terminal',
      'import',
      'continue',
      'ask',
      'notice',
    ],
    anchor: A.terminalSessions,
  },
]

/** Chat › Auto-compact, on a harness with `harness::autocompact::models` (chat-projects §3.3.1). */
const AUTOCOMPACT_FIELDS: SettingsSearchField[] = [
  {
    key: 'autocompact',
    label: 'Auto-compact',
    trail: ['Chat'],
    description: "Compact chats at a size, or at the model's limit.",
    keywords: [
      'compact',
      'autocompact',
      'claude code',
      'context',
      'tokens',
      'summary',
      'limit',
    ],
    anchor: A.autocompact,
  },
]

/** Harnesses, on an engine with `harness::harnesses::list` (chat harnesses M2). */
const HARNESS_FIELDS: SettingsSearchField[] = [
  {
    key: 'harnesses',
    label: 'Harnesses',
    trail: [],
    description: 'What runs your chats: iii, or an agent such as Claude Code.',
    keywords: ['harness', 'agent loop', 'claude code', 'codex', 'iii'],
    anchor: A.harnesses,
  },
  {
    key: 'harness-default',
    label: 'Default for new chats',
    trail: ['Harnesses'],
    description: 'What a new chat starts on.',
    keywords: ['harness', 'default'],
    anchor: A.harnessDefault,
  },
]

const PERMISSION_FIELDS: SettingsSearchField[] = [
  {
    key: 'permissions',
    label: 'Permissions',
    trail: [],
    anchor: A.permissions,
  },
  {
    key: 'default-mode',
    label: 'Default permission mode',
    trail: ['Permissions'],
    description:
      'Manual always asks. Auto runs allowlisted functions. Full never asks.',
    keywords: ['manual', 'auto', 'full', 'approval', 'approve'],
    anchor: A.defaultMode,
  },
  {
    key: 'allowlist',
    label: 'Auto-mode allowlist',
    trail: ['Permissions'],
    description: 'Functions Auto mode runs without asking.',
    keywords: ['allow list', 'approval', 'approve'],
    anchor: A.allowlist,
    fallbackAnchor: A.defaultMode,
  },
]

const TRAILING_FIELDS: SettingsSearchField[] = [
  {
    key: 'workspace',
    label: 'Workspace',
    trail: [],
    anchor: A.workspace,
  },
  {
    key: 'new-chat',
    label: 'New chat opens',
    trail: ['Workspace'],
    description: 'What the New chat button opens.',
    keywords: ['new chat', 'dialog', 'blank', 'welcome', 'compose'],
    anchor: A.newChat,
  },
  {
    key: 'tab-limit',
    label: 'Tab limit',
    trail: ['Workspace'],
    description: 'The most tabs you can have open.',
    keywords: ['tabs', 'maximum'],
    anchor: A.tabLimit,
  },
  {
    key: 'providers',
    label: 'Providers',
    trail: [],
    anchor: A.providers,
  },
  {
    key: 'setup',
    label: 'Setup',
    trail: ['Providers'],
    description: 'Connect a provider, add a decision model or take the tour.',
    keywords: [
      'setup',
      'set up',
      'wizard',
      'onboarding',
      'tour',
      'learn-iii',
      'getting started',
      'welcome',
    ],
    anchor: A.setup,
  },
  {
    key: 'model-providers',
    label: 'Model providers',
    trail: ['Providers'],
    description: 'API keys and endpoints live in LLM Router.',
    keywords: ['api keys', 'LLM router'],
    anchor: A.modelProviders,
  },
  {
    key: 'filesystem',
    label: 'Filesystem access',
    trail: [],
    anchor: A.filesystem,
  },
  {
    key: 'permanent-roots',
    label: 'Shared folders',
    trail: ['Filesystem access'],
    description: 'Folders every chat can use.',
    keywords: ['directories', 'permanent roots', 'host roots', 'grants'],
    anchor: A.permanentRoots,
  },
]

/**
 * The General page's searchable fields; Harnesses, Permissions, Projects,
 * Session descriptions, Claude Code accounts, Skip permission prompts, New
 * Claude Code sessions and Auto-compact only when they render.
 */
export function generalSearchFields(
  approvalGateAvailable: boolean,
  chat: {
    projects?: boolean
    descriptions?: boolean
    claudeAccounts?: boolean
    skipPermissions?: boolean
    autocompact?: boolean
    harnesses?: boolean
    repositories?: boolean
    terminalSessions?: boolean
  } = {},
): SettingsSearchField[] {
  return [
    ...BASE_FIELDS,
    ...(chat.harnesses ? HARNESS_FIELDS : []),
    ...(chat.repositories ? REPOSITORY_FIELDS : []),
    ...(chat.projects ? PROJECT_FIELDS : []),
    ...(chat.descriptions ? DESCRIPTION_FIELDS : []),
    ...(chat.claudeAccounts ? CLAUDE_ACCOUNT_FIELDS : []),
    ...(chat.skipPermissions ? SKIP_PERMISSION_FIELDS : []),
    ...(chat.terminalSessions ? TERMINAL_SESSION_FIELDS : []),
    ...(chat.autocompact ? AUTOCOMPACT_FIELDS : []),
    ...(approvalGateAvailable ? PERMISSION_FIELDS : []),
    ...TRAILING_FIELDS,
  ]
}
