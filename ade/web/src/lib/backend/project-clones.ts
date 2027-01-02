/**
 * Projects from an address and from nothing (`harness::projects::clone`,
 * `create-new`, `stop-clone`, `retry-clone`). The harness keeps the project
 * and says how far its clone is; the `ide` worker does the work.
 */
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import {
  accountFits,
  retryAccountClone,
  startAccountClone,
} from './account-clones'
import { type ChatProject, parseProject, parseProjectError } from './projects'

export const PROJECTS_CLONE_FUNCTION_ID = 'harness::projects::clone'
export const PROJECTS_CREATE_NEW_FUNCTION_ID = 'harness::projects::create-new'
export const PROJECTS_STOP_CLONE_FUNCTION_ID = 'harness::projects::stop-clone'
export const PROJECTS_RETRY_CLONE_FUNCTION_ID = 'harness::projects::retry-clone'

function projectIn(answer: unknown): ChatProject {
  const project = parseProject(
    (answer as { project?: unknown } | null)?.project,
  )
  if (!project) throw new Error('the harness answered without a project')
  return project
}

/** It goes into the folder for projects (`projects_folder`); so do new ones. */
export async function cloneProject(input: {
  url: string
  /** Only for a clone that runs already: it says where it is. */
  path?: string
  /** The same for the same attempt: see `attemptKey`. */
  key: string
  second_copy?: boolean
}): Promise<ChatProject> {
  const client = await getIiiClient()
  return projectIn(await client.call(PROJECTS_CLONE_FUNCTION_ID, input))
}

export async function createNewProject(input: {
  name: string
  key: string
}): Promise<{ project: ChatProject; commitError?: string }> {
  const client = await getIiiClient()
  const answer = await client.call<{ commit_failure?: { message?: unknown } }>(
    PROJECTS_CREATE_NEW_FUNCTION_ID,
    input,
  )
  const failure = answer?.commit_failure
  return {
    project: projectIn(answer),
    ...(failure
      ? {
          commitError:
            typeof failure.message === 'string' && failure.message
              ? failure.message
              : 'The first commit could not be made.',
        }
      : {}),
  }
}

export async function stopProjectClone(id: string): Promise<ChatProject> {
  const client = await getIiiClient()
  return projectIn(await client.call(PROJECTS_STOP_CLONE_FUNCTION_ID, { id }))
}

export async function retryProjectClone(
  project: ChatProject,
): Promise<ChatProject> {
  const old = project.clone
  // Only this page can use the account again, not the harness for it.
  if (old?.account) {
    const clone = await retryAccountClone(old.id)
    if (clone !== null) return clone ? { ...project, clone } : project
  }
  const client = await getIiiClient()
  const again = async (clone_id?: string) =>
    projectIn(
      await client.call(PROJECTS_RETRY_CLONE_FUNCTION_ID, {
        id: project.id,
        ...(clone_id && { clone_id }),
      }),
    )
  try {
    return await again()
  } catch (error) {
    if (!old?.account || parseProjectError(error)?.code !== 'account_needed')
      throw error
  }
  // What is stored says what was meant, and nobody looked at it since.
  if (!accountFits(old.account, old.url))
    throw new Error("That account can't be used for this address.")
  // The `ide` worker has lost it: the project waits for a new one.
  return again(
    await startAccountClone({
      account: old.account,
      url: old.url,
      path: old.path,
      // The same for the same loss, should an answer get lost as well.
      key: `${project.id}:${old.id}`,
      ...(old.repository_id && { repository_id: old.repository_id }),
    }),
  )
}

/** The harness's sentence; it is written for the person. */
export function projectErrorMessage(error: unknown): string {
  return parseProjectError(error)?.message ?? errText(error)
}

const attempts = new Map<string, string>()

/**
 * The key of an attempt: the same for the same request until it is settled, so
 * a second press, or trying again after an answer got lost, starts nothing
 * twice. It outlives the screen it was started from.
 */
export function attemptKey(request: object): string {
  const about = JSON.stringify(request)
  const held = attempts.get(about)
  if (held) return held
  const key = `ade-${crypto.randomUUID()}`
  attempts.set(about, key)
  return key
}

/**
 * The attempt is over: it has its project, or was refused. Without a clear
 * answer (`ide_unavailable`, no code at all) it isn't, and keeps its key.
 */
export function settleAttempt(request: object, error?: unknown): void {
  if (error !== undefined && !isRefusal(error)) return
  attempts.delete(JSON.stringify(request))
}

/** The harness has said no, and there is no project. */
export function isRefusal(error: unknown): boolean {
  const code = parseProjectError(error)?.code
  return code !== undefined && REFUSALS.has(code)
}

const REFUSALS: ReadonlySet<string> = new Set([
  'bad_name',
  'bad_request',
  'folder_not_absolute',
  'folder_not_free',
  'folder_taken',
  'git_needed',
  'ide_needed',
  'ide_refused',
  'key_used',
  'name_taken',
  'no_room',
  'repository_exists',
])
