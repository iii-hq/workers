/**
 * Clones with the account a service's worker has
 * (`shell::repository::clone-with-account`). The `ide` worker takes the start
 * of one from the page itself, and the harness makes the project around the
 * clone that has the same `key`.
 */
import { errorCode } from '@iii-dev/console-ui/format'
import { getIiiClient } from '@/lib/iii-client'
import { type ProjectClone, parseProjectClone } from './project-clone-status'
import { parseProjectError } from './projects'

export const CLONE_WITH_ACCOUNT_FUNCTION_ID =
  'shell::repository::clone-with-account'
const STATUS_FUNCTION_ID = 'shell::repository::status'
const STOP_FUNCTION_ID = 'shell::repository::stop'
const RETRY_FUNCTION_ID = 'shell::repository::retry'
const FORGET_FUNCTION_ID = 'shell::repository::forget'

/** The workers whose account the `ide` worker knows how to use, by host. */
const HOSTS: Readonly<Record<string, string>> = { github: 'github.com' }

/** Whether the `ide` worker knows how to use this worker's account at all. */
export function hasAccountClones(worker: string): boolean {
  return Object.hasOwn(HOSTS, worker)
}

/** Whether this worker's account can be used for the repository at `url`. */
export function accountFits(worker: string, url: string): boolean {
  return (
    hasAccountClones(worker) &&
    URL.canParse(url) &&
    new URL(url).host.toLowerCase() === HOSTS[worker]
  )
}

/** The worker's account can't clone this. Nothing is left of the clone. */
export class AccountCloneError extends Error {
  constructor(
    message: string,
    /** `login_refused`, `not_found`, … */
    readonly reason: string,
  ) {
    super(message)
  }
}

/** The clone's id, once it runs. */
export async function startAccountClone(input: {
  account: string
  url: string
  path: string
  key: string
  repository_id?: number
}): Promise<string> {
  const client = await getIiiClient()
  const answer = await client.call<{ clone?: { id?: unknown } } | null>(
    CLONE_WITH_ACCOUNT_FUNCTION_ID,
    input,
  )
  const id = answer?.clone?.id
  if (typeof id !== 'string') throw new Error('The answer names no clone.')
  return id
}

/** What the `ide` worker says, to this page or to the harness. */
function ideCode(error: unknown): string | undefined {
  return parseProjectError(error)?.ide_code ?? errorCode(error) ?? undefined
}

/** The folder above the clone's is missing, or the worker has no such clone. */
export const isUnknown = (error: unknown): boolean => ideCode(error) === 'S211'
/** Something else is in the folder. */
export const isNotFree = (error: unknown): boolean => ideCode(error) === 'S213'
/** The folder is a clone of this repository already. */
export const isHereAlready = (error: unknown): boolean =>
  ideCode(error) === 'S228'

const ASK_EVERY_MS = 300
/** The service is asked first, which takes a second or two. */
const VERDICT_MS = 10_000

/**
 * Waits until the service has let the account in, and throws when it hasn't:
 * told on the page, instead of as a project that failed. A clone behind others
 * in the line, and a slow service, are not waited for.
 */
export async function accountIsLetIn(id: string): Promise<void> {
  const client = await getIiiClient()
  const end = Date.now() + VERDICT_MS
  while (Date.now() < end) {
    const answer = await client
      .call<{ clones?: unknown[] } | null>(STATUS_FUNCTION_ID, { id })
      .catch(() => null)
    const status = answer?.clones?.[0] as
      | {
          state?: unknown
          account?: { login?: unknown }
          failure?: { reason?: unknown; message?: unknown }
        }
      | undefined
    if (status?.state === 'failed') {
      await takeBackClone(id)
      const { reason, message } = status.failure ?? {}
      throw new AccountCloneError(
        typeof message === 'string' ? message : 'The clone failed.',
        typeof reason === 'string' ? reason : '',
      )
    }
    if (status?.state !== 'running' || status.account?.login) return
    await new Promise((resolve) => setTimeout(resolve, ASK_EVERY_MS))
  }
}

/** Ends a clone that got no project: nobody would see it. */
export async function takeBackClone(id: string): Promise<void> {
  const client = await getIiiClient()
  try {
    await client.call(STOP_FUNCTION_ID, { id })
    await client.call(FORGET_FUNCTION_ID, { id })
  } catch (error) {
    if (import.meta.env.DEV)
      console.warn('[projects] a clone could not be taken back', error)
  }
}

/**
 * The same clone once more, with its account. The harness hears of it.
 * `null` when the `ide` worker has lost it.
 */
export async function retryAccountClone(
  id: string,
): Promise<ProjectClone | undefined | null> {
  const client = await getIiiClient()
  try {
    return parseProjectClone(await client.call(RETRY_FUNCTION_ID, { id }))
  } catch (error) {
    if (isUnknown(error)) return null
    throw error
  }
}

/* ── with whom ── */

const CHOICE_KEY = 'iii.clone-with-account'

/** Yes, unless somebody chose otherwise in this browser. */
export function loadCloneWithAccount(): boolean {
  try {
    return localStorage.getItem(CHOICE_KEY) !== 'no'
  } catch {
    return true
  }
}

export function saveCloneWithAccount(yes: boolean): void {
  try {
    localStorage.setItem(CHOICE_KEY, yes ? 'yes' : 'no')
  } catch {
    // Then it's asked again next time.
  }
}
