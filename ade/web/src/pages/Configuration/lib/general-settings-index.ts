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
  notifications: 'settings-general-notifications',
  completionBell: 'settings-general-completion-bell',
  chatNotices: 'settings-general-chat-notifications',
  noticesOnlyNeedsYou: 'settings-general-notifications-only-needs-you',
  noticesNames: 'settings-general-notifications-names',
  noticesWords: 'settings-general-notifications-words',
  notificationWays: 'settings-general-notifications-ways',
  wayTest: 'settings-general-notifications-way-test',
  wayTitles: 'settings-general-notifications-way-titles',
  wayQuiet: 'settings-general-notifications-way-quiet',
  wayNeedsYou: 'settings-general-notifications-way-needs-you',
  noticesPhone: 'settings-general-notifications-phone',
  noticesQuietHours: 'settings-general-notifications-quiet-hours',
  uiSounds: 'settings-general-ui-sounds',
  soundCheck: 'settings-general-sound-check',
  chat: 'settings-general-chat',
  sendKey: 'settings-general-send-key',
  projects: 'settings-general-projects',
  sessionDescriptions: 'settings-general-session-descriptions',
  claudeAccounts: 'settings-general-claude-accounts',
  skipPermissions: 'settings-general-skip-permissions',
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
  {
    key: 'notifications',
    label: 'Notifications',
    trail: [],
    anchor: A.notifications,
  },
]

/** Notifications › Completion bell, on an engine without chat notices. */
const BELL_FIELDS: SettingsSearchField[] = [
  {
    key: 'completion-bell',
    label: 'Completion bell',
    trail: ['Notifications'],
    description: 'Rings when a chat finishes.',
    keywords: ['sound', 'audio', 'chime', 'tone', 'finished'],
    anchor: A.completionBell,
  },
]

/** Notifications for chats, on a harness with `harness::notices::*`. */
const NOTICE_FIELDS: SettingsSearchField[] = [
  {
    key: 'chat-notifications',
    label: 'Chat notifications',
    trail: ['Notifications'],
    description: 'When a chat finishes, fails or needs you, on this device.',
    keywords: [
      'notification',
      'sound',
      'bell',
      'alert',
      'completion',
      'input',
      'approval',
      'desktop',
      'toast',
    ],
    anchor: A.chatNotices,
  },
]

/** What only a harness that tells of chats has. */
const CHAT_NOTICE_FIELDS: SettingsSearchField[] = [
  {
    key: 'notifications-only-needs-you',
    label: 'Only when a chat needs me',
    trail: ['Notifications'],
    description: 'Finished turns stay quiet.',
    keywords: ['quiet', 'completion', 'finished', 'approval', 'failure'],
    anchor: A.noticesOnlyNeedsYou,
  },
  {
    key: 'notifications-names',
    label: 'Show chat names in system notifications',
    trail: ['Notifications'],
    keywords: ['privacy', 'title', 'name', 'hide'],
    anchor: A.noticesNames,
  },
]

/** What the notifications worker brings. */
const SENT_FIELDS: SettingsSearchField[] = [
  {
    key: 'notifications-words',
    label: 'Show what agents send in system notifications',
    trail: ['Notifications'],
    keywords: ['privacy', 'words', 'title', 'hide', 'locked'],
    anchor: A.noticesWords,
  },
]

/** The phone, once a worker offers a way to one. */
const PHONE_NOTICE_FIELDS: SettingsSearchField[] = [
  {
    key: 'notifications-phone',
    label: 'Phone',
    trail: ['Notifications'],
    description: 'What reaches your phone, set once for all devices.',
    keywords: ['push', 'mobile', 'notification'],
    anchor: A.noticesPhone,
  },
  {
    key: 'notifications-quiet-hours',
    label: 'Quiet hours',
    trail: ['Notifications'],
    description: 'Only what needs you reaches your phone.',
    keywords: ['night', 'do not disturb', 'phone', 'sleep'],
    anchor: A.noticesQuietHours,
    fallbackAnchor: A.noticesPhone,
  },
]

const AWAY = ['Notifications', 'Away from the ADE']
const WAY_FIELDS: SettingsSearchField[] = [
  {
    key: 'notifications-ways',
    label: 'Away from the ADE',
    trail: ['Notifications'],
    keywords: ['ways', 'push', 'phone', 'mobile', 'worker', 'console'],
    anchor: A.notificationWays,
  },
  {
    key: 'notifications-way-test',
    label: 'Send a test',
    trail: AWAY,
    keywords: ['phone', 'delivery'],
    anchor: A.wayTest,
    fallbackAnchor: A.notificationWays,
  },
  {
    key: 'notifications-way-titles',
    label: 'Show titles there',
    trail: AWAY,
    keywords: ['phone', 'privacy', 'locked'],
    anchor: A.wayTitles,
    fallbackAnchor: A.notificationWays,
  },
  {
    key: 'notifications-way-quiet',
    label: 'Quiet hours',
    trail: AWAY,
    keywords: ['night', 'phone', 'do not disturb', 'sleep', 'time zone'],
    anchor: A.wayQuiet,
    fallbackAnchor: A.notificationWays,
  },
  {
    key: 'notifications-way-needs-you',
    label: 'Questions and approvals still get through',
    trail: AWAY,
    keywords: ['quiet hours', 'needs-you', 'exception'],
    anchor: A.wayNeedsYou,
    fallbackAnchor: A.notificationWays,
  },
]

const SOUND_AND_CHAT_FIELDS: SettingsSearchField[] = [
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

/** Chat › Session descriptions, on an engine with the chat settings. */
const DESCRIPTION_FIELDS: SettingsSearchField[] = [
  {
    key: 'session-descriptions',
    label: 'Session descriptions',
    trail: ['Chat'],
    description: 'A one-line summary on each chat.',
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
 * Session descriptions, Claude Code accounts, Skip permission prompts,
 * Auto-compact and the notices only when they render.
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
    notices?: boolean
    notifications?: boolean
    notificationWays?: boolean
    phoneNotices?: boolean
  } = {},
): SettingsSearchField[] {
  return [
    ...BASE_FIELDS,
    ...(chat.notices || chat.notifications ? NOTICE_FIELDS : BELL_FIELDS),
    ...(chat.notices ? CHAT_NOTICE_FIELDS : []),
    ...(chat.notifications ? SENT_FIELDS : []),
    ...(chat.notices && chat.phoneNotices ? PHONE_NOTICE_FIELDS : []),
    ...(chat.notificationWays ? WAY_FIELDS : []),
    ...SOUND_AND_CHAT_FIELDS,
    ...(chat.harnesses ? HARNESS_FIELDS : []),
    ...(chat.projects ? PROJECT_FIELDS : []),
    ...(chat.descriptions ? DESCRIPTION_FIELDS : []),
    ...(chat.claudeAccounts ? CLAUDE_ACCOUNT_FIELDS : []),
    ...(chat.skipPermissions ? SKIP_PERMISSION_FIELDS : []),
    ...(chat.autocompact ? AUTOCOMPACT_FIELDS : []),
    ...(approvalGateAvailable ? PERMISSION_FIELDS : []),
    ...TRAILING_FIELDS,
  ]
}
