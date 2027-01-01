/**
 * What a repository says about itself (`shell::workspace::project-file` of the
 * `ide` worker): the name and colour its `iii.project.json` or `t3.json`
 * suggests for a project, and what in that file doesn't count. The icon it
 * names comes with the automatic one (`./project-found-icon.ts`).
 */
import { getIiiClient } from '@/lib/iii-client'
import { isProjectColor, PROJECT_NAME_MAX, type ProjectColor } from './projects'

export const PROJECT_FILE_FUNCTION_ID = 'shell::workspace::project-file'

export interface IgnoredField {
  field: string
  reason: string
}

export interface ProjectFile {
  path: string
  name?: string
  color?: ProjectColor
  /** What stands in the file and doesn't count. */
  ignored: IgnoredField[]
  /** How many more there are. */
  moreIgnored: number
  /** Why nothing in the file counts. */
  error?: string
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value.trim() : undefined
}

/** The answer out of untrusted JSON; null when no folder has a file. */
export function parseProjectFile(raw: unknown): ProjectFile | null {
  const record = (raw ?? {}) as Record<string, unknown>
  const path = text(record.path)
  if (!path) return null
  const name = text(record.name)
  const error = text(record.error)
  const ignored = Array.isArray(record.ignored) ? record.ignored : []
  return {
    path,
    ...(name && [...name].length <= PROJECT_NAME_MAX ? { name } : {}),
    ...(isProjectColor(record.color) ? { color: record.color } : {}),
    ...(error ? { error } : {}),
    ignored: ignored.flatMap((one) => {
      const { field } = one ?? {}
      const reason = text(one?.reason)
      return typeof field === 'string' && reason ? [{ field, reason }] : []
    }),
    moreIgnored: Number.isInteger(record.more_ignored)
      ? Math.max(0, record.more_ignored as number)
      : 0,
  }
}

export async function readProjectFile(
  folders: readonly string[],
): Promise<ProjectFile | null> {
  const client = await getIiiClient()
  return parseProjectFile(
    await client.call(PROJECT_FILE_FUNCTION_ID, { folders }),
  )
}
