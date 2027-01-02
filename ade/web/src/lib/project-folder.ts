import { upsertSavedFolder } from '@/lib/backend/folders'
import {
  DEFAULT_HARNESS_ID,
  getHarnessCatalog,
  type HarnessCatalog,
  harnessEntry,
  sessionHarnessId,
} from '@/lib/harnesses'
import { getSession } from '@/lib/sessions/api'
import { validateWorkspaceDir } from '@/lib/working-dir'
import type { Conversation } from '@/types/chat'

/** What a move says when the folder has to wait for the turn. */
export const FOLDER_WAITS = 'The chat is working, so its folder stays.'

const held = (meta?: Record<string, unknown>) =>
  meta?.read_only === true || Object.hasOwn(meta ?? {}, 'held_to_folder')

export function canChangeProjectFolder(
  chat: Conversation | undefined,
  harnesses: HarnessCatalog,
): boolean {
  const metadata = chat?.sessionMetadata
  // Locked while a turn runs, like the folder picker. One that waits for an
  // approval runs too.
  if (chat?.status === 'working') return false
  if (!chat?.workingDir || held(metadata)) return false
  if (
    chat.draft ||
    (chat.started === false &&
      !metadata?.external_source &&
      chat.messages.every((message) => message.role === 'system'))
  )
    return true
  const id =
    sessionHarnessId({ harness: chat.harness, metadata }) ?? DEFAULT_HARNESS_ID
  return (
    id === DEFAULT_HARNESS_ID ||
    id.startsWith('acp-') ||
    harnessEntry(harnesses, id).capabilities.follows_folder === true
  )
}

/** `now` is the folder it should be in: the list may not know the newest. */
export async function checkedFolder(
  folder: string,
  chat: Conversation | undefined,
  now: string,
) {
  if (chat?.status === 'working') throw new Error(FOLDER_WAITS)
  if (!chat || !canChangeProjectFolder(chat, getHarnessCatalog()))
    throw new Error("This chat can't change folders.")
  const result = await validateWorkspaceDir(folder)
  if (!result.ok) throw new Error(result.error)
  // Another client may have picked a folder or the session gained a hold.
  if (!chat.draft) {
    const session = await getSession(chat.id)
    if (!session || held(session.metadata))
      throw new Error("This chat can't change folders.")
    const scope = session.metadata?.fs_scope as { root?: string } | undefined
    if (scope?.root && scope.root !== now)
      throw new Error("The chat's folder changed. Open it to check.")
  }
  await upsertSavedFolder(result.path)
  return result.path
}
