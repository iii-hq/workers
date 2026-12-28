/** A project from a repository's address, asked for once and answered once. */
import { applyProject, refreshChatProjects } from '@/hooks/use-chat-projects'
import {
  AccountCloneError,
  accountIsLetIn,
  missesParent,
  startAccountClone,
  takeBackClone,
} from '@/lib/backend/account-clones'
import {
  attemptKey,
  cloneProject,
  isRefusal,
  projectErrorMessage,
  settleAttempt,
} from '@/lib/backend/project-clones'
import { type ChatProject, parseProjectError } from '@/lib/backend/projects'
import { holdProjectCloneToasts } from '@/lib/project-clones'
import { readyFolder } from './add-folder-project'
import { getBrowseParentPath, normalizeProjectPathForDispatch } from './paths'

export interface CloneAttempt {
  readonly url: string
  readonly path: string
  readonly older_files_later?: true
  readonly second_copy?: true
  /** The worker whose signed-in account is used; else git's own sign-in. */
  readonly account?: string
}

export type CloneOutcome =
  | { readonly kind: 'cloning'; readonly project: ChatProject }
  /** Another project here has this repository. */
  | {
      readonly kind: 'repository-exists'
      readonly projectId: string
      readonly projectName: string
    }
  /** The folder is one of this project's. */
  | {
      readonly kind: 'folder-taken'
      readonly projectId: string | undefined
      readonly message: string
    }
  | {
      readonly kind: 'refused'
      readonly message: string
      /** The account can't be used at all, whatever the repository. */
      readonly noAccount?: boolean
    }

/**
 * The folders above the clone's are made only when the harness has nothing
 * against the address and misses them: a refused one leaves nothing behind.
 */
async function cloneIntoFolder(attempt: CloneAttempt): Promise<ChatProject> {
  const { account, ...rest } = attempt
  const request = { ...rest, key: attemptKey(attempt) }
  const start = () =>
    account ? cloneWithAccount(account, request) : cloneProject(request)
  try {
    return await start()
  } catch (error) {
    const parent = getBrowseParentPath(attempt.path)
    if (!missesParent(error) || !parent) throw error
    await readyFolder(normalizeProjectPathForDispatch(parent))
    return await start()
  }
}

/**
 * The clone first, then the project for it: the harness finds the clone by its
 * key. One it wants no project for ends again. Without a clear answer it goes
 * on, as the same key finds it the next time.
 */
async function cloneWithAccount(
  account: string,
  request: Parameters<typeof cloneProject>[0],
): Promise<ChatProject> {
  const { url, path, key } = request
  const id = await startAccountClone({ account, url, path, key })
  await accountIsLetIn(id)
  try {
    return await cloneProject(request)
  } catch (error) {
    if (isRefusal(error)) await takeBackClone(id)
    throw error
  }
}

export async function startProjectClone(
  attempt: CloneAttempt,
): Promise<CloneOutcome> {
  // The harness tells of the project before this call has its answer.
  const release = holdProjectCloneToasts()
  try {
    const project = await cloneIntoFolder(attempt)
    settleAttempt(attempt)
    applyProject(project)
    void refreshChatProjects()
    return { kind: 'cloning', project }
  } catch (error) {
    if (error instanceof AccountCloneError) {
      settleAttempt(attempt)
      return {
        kind: 'refused',
        message: error.message,
        noAccount: error.reason === 'login_refused',
      }
    }
    settleAttempt(attempt, error)
    const message = projectErrorMessage(error)
    const refused = parseProjectError(error)
    if (refused?.code === 'repository_exists' && refused.project_id)
      return {
        kind: 'repository-exists',
        projectId: refused.project_id,
        projectName: refused.project_name ?? '',
      }
    if (refused?.code === 'folder_taken')
      return { kind: 'folder-taken', projectId: refused.project_id, message }
    return { kind: 'refused', message }
  } finally {
    release()
  }
}
