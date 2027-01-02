import type { ChatProject, ChatSettings } from '@/lib/backend/projects'

/**
 * What a merge starts with: for every project in the harness's Chat settings
 * (`repositories`), and in a project's record for that one alone. A field that
 * is missing there follows the Chat setting.
 */

export const MERGE_METHODS = ['merge', 'squash', 'rebase'] as const
export type MergeMethod = (typeof MERGE_METHODS)[number]

export interface RepositorySettings {
  /** `null`: the one last chosen on this device. */
  merge_method: MergeMethod | null
  /** The lines agents put into a message about themselves. */
  remove_agent_credits: boolean
}
export type OwnRepositorySettings = Partial<RepositorySettings>

const fieldsOf = (value: unknown): Record<string, unknown> =>
  value && typeof value === 'object' ? (value as Record<string, unknown>) : {}

const methodFrom = (value: unknown) =>
  MERGE_METHODS.find((method) => method === value)

/** `null` on a harness that doesn't have them: then nothing is offered. */
export function repositorySettings(
  settings: ChatSettings | null,
): RepositorySettings | null {
  if (!settings || !('repositories' in settings)) return null
  const { merge_method, remove_agent_credits } = fieldsOf(settings.repositories)
  return {
    merge_method: methodFrom(merge_method) ?? null,
    remove_agent_credits: remove_agent_credits !== false,
  }
}

/** Only what the project says itself. */
export function ownSettings({
  repositories,
}: Pick<ChatProject, 'repositories'>): OwnRepositorySettings {
  const fields = fieldsOf(repositories)
  const merge_method = methodFrom(fields.merge_method)
  const { remove_agent_credits } = fields
  return {
    ...(merge_method ? { merge_method } : {}),
    ...(typeof remove_agent_credits === 'boolean'
      ? { remove_agent_credits }
      : {}),
  }
}
