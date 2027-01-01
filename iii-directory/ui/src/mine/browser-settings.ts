// Only what a person chose. What a page notes by itself, such as the last model used, isn't here. The console scopes localStorage to the current iii.
export const browserSettings = [
  { key: 'iii-theme', name: 'Theme' },
  { key: 'iii-completion-bell-enabled', name: 'Completion bell' },
  { key: 'iii-ui-sounds-enabled', name: 'Interface sounds' },
  { key: 'iii-send-key', name: 'Shortcut to send a message' },
  { key: 'iii-new-chat-mode', name: 'How new chats open' },
  { key: 'iii.composer.starters.hidden', name: 'Suggestions for a new chat' },
  { key: 'iii-chat-list-view', name: 'Chat list layout' },
  { key: 'iii-chat-pinned-models', name: 'Pinned models' },
  { key: 'iii-context-order', name: 'Order of sections in Context' },
  { key: 'iii-context-hidden', name: 'Hidden sections in Context' },
  { key: 'iii.quick-edit.model', name: 'Model for quick edits' },
  { key: 'iii.quick-edit.effort', name: 'Reasoning level for quick edits' },
  { key: 'iii.computer.pointer-mode', name: 'Pointer controls for the remote desktop' },
  { key: 'iii-console:database:sql-row-limit', name: 'Rows per page in database results' },
  { key: 'iii::ide::scm-view-mode', name: 'Layout of changed files' },
  { key: 'iii::ide::scm-show-unversioned', name: 'Show files Git doesn’t track' },
  { key: 'iii::ide::timeline-view-mode', name: 'Timeline layout' },
  { key: 'iii-voice-dictation-key', name: 'Dictation shortcut' },
] as const

export const generalSettings = new Set<string>([
  'iii-theme',
  'iii-completion-bell-enabled',
  'iii-ui-sounds-enabled',
  'iii-send-key',
  'iii-new-chat-mode',
])

/** The settings that were changed in this browser; none when it keeps nothing. */
export function changedSettings() {
  try {
    return browserSettings.filter(({ key }) => window.localStorage.getItem(key) !== null)
  } catch {
    return []
  }
}
