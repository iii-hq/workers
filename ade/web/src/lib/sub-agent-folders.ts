/**
 * Where a chat's sub-agents work. One can have a git worktree of its own, or a
 * folder its parent named, and the parent's reply then speaks of files that are
 * only there.
 */
import { type CallFn, callOr } from './attachments/shared'

export interface SubAgentFolders {
  folders: string[]
  /** False when there are more than these. */
  complete: boolean
}

/** Each is a checkout to look through on one click. */
const FOLDERS = 8

interface ListWire {
  sessions?: {
    created_at: number
    metadata?: {
      parent_session_id?: unknown
      fs_scope?: { root?: unknown } | null
    } | null
  }[]
  next_cursor?: string | null
}

/** The folders of the sub-agents `chatId` had started by `at`, the latest first. */
export async function subAgentFolders(
  chatId: string,
  at: number,
  invoke?: CallFn,
): Promise<SubAgentFolders> {
  const { sessions = [], next_cursor } = (await callOr(invoke)(
    'session::list',
    { metadata: { parent_session_id: chatId }, limit: 200 },
  )) as ListWire
  const roots = sessions
    .filter(
      ({ created_at, metadata }) =>
        metadata?.parent_session_id === chatId && created_at <= at,
    )
    .sort((a, b) => b.created_at - a.created_at)
    .map(({ metadata }) => metadata?.fs_scope?.root)
    .filter((root) => typeof root === 'string' && root.startsWith('/'))
  const folders = [...new Set(roots as string[])]
  return {
    folders: folders.slice(0, FOLDERS),
    complete: !next_cursor && folders.length <= FOLDERS,
  }
}
