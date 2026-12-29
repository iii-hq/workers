import type { ConsoleConfigValue } from '@/lib/console-config'

/**
 * Whether a new chat asks for its project: `ask` when there are several, or
 * `last` to take the one used last. `newChat.project` in the ADE's
 * configuration entry, so it holds in every browser on this engine.
 */
export type NewChatProject = 'ask' | 'last'

export const DEFAULT_NEW_CHAT_PROJECT: NewChatProject = 'ask'

function section(value: ConsoleConfigValue | null | undefined) {
  const newChat = value?.newChat
  return newChat && typeof newChat === 'object' && !Array.isArray(newChat)
    ? (newChat as Record<string, unknown>)
    : {}
}

export function parseNewChatProject(
  value: ConsoleConfigValue | null | undefined,
): NewChatProject {
  return section(value).project === 'last' ? 'last' : DEFAULT_NEW_CHAT_PROJECT
}

export function withNewChatProject(
  value: ConsoleConfigValue,
  project: NewChatProject,
): ConsoleConfigValue {
  return { ...value, newChat: { ...section(value), project } }
}
