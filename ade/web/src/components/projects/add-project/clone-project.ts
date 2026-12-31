/**
 * A project from a repository's address, asked for once and answered once. It
 * goes into the folder for projects, and nobody is asked for another place.
 */
import { applyProject, refreshChatProjects } from '@/hooks/use-chat-projects'
import {
  AccountCloneError,
  accountIsLetIn,
  isHereAlready,
  isNotFree,
  isUnknown,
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
  /** Another project may have it, and its folder's name may be taken. */
  readonly second_copy?: true
  /** With the signed-in account of this worker; else with git's own sign-in.
   *  The page starts such a clone itself, so it says into which folder. */
  readonly withAccount?: { readonly worker: string; readonly path: string }
}

export type CloneOutcome =
  | { readonly kind: 'cloning'; readonly project: ChatProject }
  /** Another project here has this repository. */
  | {
      readonly kind: 'repository-exists'
      readonly projectId: string
      readonly projectName: string
    }
  | {
      readonly kind: 'refused'
      readonly message: string
      /** The account can't be used at all, whatever the repository. */
      readonly noAccount?: boolean
    }

/** Runs `start` with the key of `request`, which ends with a clear answer. */
async function once<Request extends object>(
  request: Request,
  start: (request: Request & { key: string }) => Promise<ChatProject>,
): Promise<ChatProject> {
  try {
    const project = await start({ ...request, key: attemptKey(request) })
    settleAttempt(request)
    return project
  } catch (error) {
    // The account's verdict is a clear answer without a code of the harness.
    if (error instanceof AccountCloneError) settleAttempt(request)
    else settleAttempt(request, error)
    throw error
  }
}

/** The name is taken: by another project's folder, or by what is in it. */
function isTaken(error: unknown): boolean {
  const code = parseProjectError(error)?.code
  return (
    code === 'folder_taken' || code === 'folder_not_free' || isNotFree(error)
  )
}

/**
 * Nobody chooses the folder, so one of that name with something else in it is
 * no reason to stop: as a second copy, the clone gets the next free name.
 */
async function cloneSomewhereFree({
  url,
  second_copy,
}: CloneAttempt): Promise<ChatProject> {
  const request = second_copy ? { url, second_copy } : { url }
  try {
    return await once(request, cloneProject)
  } catch (error) {
    if (second_copy || !isTaken(error)) throw error
    return await once({ url, second_copy: true }, cloneProject)
  }
}

/** So many numbers are tried, as the harness does. */
const COPIES = 50

/** The same with an account: `web`, then `web-2`, `web-3` and so on. */
async function cloneWithAccount(
  { url, second_copy }: CloneAttempt,
  { worker: account, path: first }: NonNullable<CloneAttempt['withAccount']>,
): Promise<ChatProject> {
  for (let number = 1; ; number += 1) {
    const path = number === 1 ? first : `${first}-${number}`
    const copy = second_copy ? { second_copy } : {}
    try {
      return await once({ account, url, path, ...copy }, startWithAccount)
    } catch (error) {
      const here = isHereAlready(error)
      // It is there: a project like any other, and nothing is fetched.
      if (here && !second_copy) return await once({ url, path }, cloneProject)
      if (!(here || isTaken(error)) || number === COPIES) throw error
    }
  }
}

/**
 * The clone first, then the project for it: the harness finds the clone by its
 * key. One it wants no project for ends again. Without a clear answer it goes
 * on, as the same key finds it the next time.
 */
async function startWithAccount({
  account,
  ...request
}: {
  account: string
  url: string
  path: string
  key: string
  second_copy?: true
}): Promise<ChatProject> {
  const { url, path, key } = request
  const start = () => startAccountClone({ account, url, path, key })
  const id = await start().catch(async (error: unknown) => {
    // The folder for projects is made when it is needed, not before.
    const parent = getBrowseParentPath(path)
    if (!isUnknown(error) || !parent) throw error
    await readyFolder(normalizeProjectPathForDispatch(parent))
    return await start()
  })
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
    const project = attempt.withAccount
      ? await cloneWithAccount(attempt, attempt.withAccount)
      : await cloneSomewhereFree(attempt)
    applyProject(project)
    void refreshChatProjects()
    return { kind: 'cloning', project }
  } catch (error) {
    if (error instanceof AccountCloneError)
      return {
        kind: 'refused',
        message: error.message,
        noAccount: error.reason === 'login_refused',
      }
    const refused = parseProjectError(error)
    if (refused?.code === 'repository_exists' && refused.project_id)
      return {
        kind: 'repository-exists',
        projectId: refused.project_id,
        projectName: refused.project_name ?? '',
      }
    return { kind: 'refused', message: projectErrorMessage(error) }
  } finally {
    release()
  }
}
