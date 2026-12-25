/**
 * What an error says of a change: iii cloud or the worker said no, or nobody
 * knows. A no is only what is known to be one. An answer that got lost, a
 * server that failed and a code nobody here knows leave it open: it may have
 * gone through.
 */

import { SECOND } from './words'

/**
 * How long the worker may still be at it after it was asked, in the worst
 * case: it looks up who asks, sends each request over its socket, and where
 * that one breaks once more over HTTP. Only after that may what shows nowhere be
 * called not done. `test/became-model.test.ts` reads the worker's own numbers.
 */
export const lasts = (requests = 1): number => (WHO + requests * (SOCKET + HTTP) + SPARE) * SECOND
export const [WHO, SOCKET, HTTP] = [10, 60, 60]
/** The way to the worker, and what iii cloud does with it once it has it. */
const SPARE = 20
/** A value: where its environment is, how it is, what is set there, and then the value itself. */
export const VALUE = 4
/** A hand-off: the same, what went wrong, and a folder for the agent. */
export const HANDOFF = 5

/** Said before anything left this device, or by who runs the function: this try did nothing, and says nothing of one before it. */
const HERE: ReadonlySet<string> = new Set(
  'not_connected offline denied forbidden invalid invalid_argument unsupported quota busy function_not_found'.split(
    ' ',
  ),
)
export const isHere = (error: unknown): boolean =>
  HERE.has(String((error as { code?: unknown } | null)?.code)) && !statusOf(error as { status?: unknown } | null)
/**
 * Somebody else did it, or did something else, before this one got there: what
 * is said then, with what is so now. This one wasn't done, and there is nothing
 * of it to undo.
 */
export class Meanwhile {
  constructor(readonly says: string) {}
}
/** What is made out here of an answer that came. */
const READ = 'NOT_GIVEN NOT_COPIED'
/** What the worker says no with, before or instead of doing it. `test/became-model.test.ts` reads its source: a new one has to be put here, or there among what leaves it open. */
const WORKER = `AGENT_BUSY ALREADY_BOUND ALREADY_SET ASK_AN_OWNER ASK_THE_PERSON BOUND_BY_CLOUD BRANCH_MOVED
BROWSER_SESSION_ONLY BROWSER_SIGN_IN_UNAVAILABLE CHAT_CANT_ACT CHECK_FIRST CLONE_FAILED CONFIRM_AGAIN CONFLICT
DATABASE_FROM_CLOUD DEPLOY_BUSY DEVICE_CODE_EXPIRED ENVIRONMENT_CHANGED ENVIRONMENT_DELETED FOLDER_MISSING
FORBIDDEN GH_NOT_LOGGED_IN GIT_IDENTITY_MISSING GIT_FAILED GIVEN_ELSEWHERE HANDOFF_ENDED IDEMPOTENCY_KEY_REUSED
INVALID_REQUEST KEY_REJECTED KEY_SIGN_IN_UNAVAILABLE KEY_WRONG_ENVIRONMENT MANIFEST_NOT_FOUND MERGE_CONFLICT
MERGE_IN_PROGRESS MODE_REQUIRED MOVED_ON NAME_NOT_ALLOWED NEEDS_BROWSER_SIGN_IN NOTHING_CHANGED
NOTHING_TO_PROMOTE NOT_AUTHORIZED NOT_AUTOMATIC NOT_A_GIT_REPO NOT_A_SECRET NOT_CONNECTED NOT_FOUND NOT_IMPORTED
NOT_IN_BRANCH NOT_KEPT NOT_OPEN NOT_READY NOT_READ_BY_FILE NOT_SAVED NOT_TRIED NOT_WAITING NOT_YOUR_HANDOFF
NO_ACCESS NO_AGENT NO_COMMITS NO_ENVIRONMENT NO_FOLDER NO_GITHUB_REMOTE NO_PROJECT NO_REPOSITORY PERSONS_DATA
PERSON_ONLY PRODUCTION_IS_THE_PERSONS PROJECT_DELETED REPOSITORY_MISMATCH ROLE_REQUIRED SECRET_VIA_API
SIGN_IN_REQUIRED TOOL_MISSING VALIDATION_FAILED VAULT_UNAVAILABLE WHAT_TO_FIX WORKTREE_FAILED
WORKTREE_PATH_TAKEN WRONG_CHAT`
const NO: ReadonlySet<string> = new Set([...HERE, ...`${READ} ${WORKER}`.split(/\s+/)])

/** The worker puts iii cloud's status in its sentence: `… (HTTP 409)`. */
const statusOf = (e: { status?: unknown; message?: unknown } | null): number =>
  Number(e?.status) || Number(/\(HTTP (\d{3})\)/.exec(String(e?.message))?.[1]) || 0

/** Whether it surely wasn't done. */
export function isNo(error: unknown): boolean {
  const e = error as { code?: unknown; message?: unknown; status?: unknown } | null
  const status = statusOf(e)
  // Of a request that ran out of time nobody knows how far it got.
  if (status) return status >= 400 && status < 500 && status !== 408
  // The worker calls a value it had no answer about `not saved` too.
  return NO.has(String(e?.code)) && !(e?.code === 'NOT_SAVED' && /didn.t answer\. /.test(String(e.message)))
}
/** Whether nothing came back that says anything: there is no reason to tell then. */
export const isSilent = (error: unknown): boolean =>
  statusOf(error as { status?: unknown } | null) >= 500 ||
  /^(timeout|connection_lost|CLOUD_UN.*|invocation_stopped)$/.test(String((error as { code?: unknown } | null)?.code))
