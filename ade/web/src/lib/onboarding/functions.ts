/**
 * Setup calls functions other workers register — `compose::add` from the
 * Compose daemon, `secrets::set` from the secrets worker, `router::*` from
 * llm-router, `judge::models::list` from the judge hub. Right after a stack
 * starts, or right after setup added the worker itself, those functions may
 * not be registered yet: a call then fails with `function_not_found`, which
 * reads as "it does not work" when it means "not yet".
 *
 * `awaitFunctions` closes that race the way every other wait here does
 * (`./event-wait`): the registry announcements are observed first, the
 * registry is read once, and read again on each announcement, so a function
 * that registers between the two is never missed. Meanwhile the caller's
 * `report` says who is being waited on, and the deadline names the worker
 * that never came.
 */

import { isFunctionNotFound } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { waitForEvents } from './event-wait'

/** The engine calls this when the function registry changes. */
export const FUNCTIONS_CHANGED_FN = 'engine::on-functions-changed'
/** ...and this when a worker connects, updates, or leaves. */
const WORKERS_CHANGED_FN = 'engine::on-workers-changed'
const FUNCTIONS_LIST_FN = 'engine::functions::list'

/** A worker that connected has registered its functions well within this. */
export const FUNCTIONS_TIMEOUT_MS = 120_000
/** One extra registry read after this long without an announcement. */
const FUNCTIONS_SILENCE_MS = 15_000
const LIST_TIMEOUT_MS = 10_000

/**
 * Who registers a function, by its prefix, as setup names them — and the
 * command that brings the worker when it is not running at all.
 */
const OWNERS: readonly {
  prefix: string
  title: string
  /** How to bring it, when there is a way other than waiting. */
  bring?: string
}[] = [
  {
    prefix: 'compose::',
    title: 'the Compose daemon',
    bring: 'Start the project with `iii compose --up`, then try again.',
  },
  { prefix: 'configuration::', title: 'the engine' },
  { prefix: 'engine::', title: 'the engine' },
  { prefix: 'secrets::', title: 'the secrets worker' },
  { prefix: 'router::', title: 'llm-router' },
  { prefix: 'judge::', title: 'the decision worker' },
  { prefix: 'ade::', title: 'the ADE worker' },
]

/** `the Compose daemon` for `compose::add`; the worker prefix for a stranger. */
export function functionOwner(functionId: string): string {
  const owner = OWNERS.find((entry) => functionId.startsWith(entry.prefix))
  if (owner) return owner.title
  const prefix = functionId.split('::')[0]
  return prefix ? `the ${prefix} worker` : 'its worker'
}

function ownerBring(functionId: string): string | undefined {
  return OWNERS.find((entry) => functionId.startsWith(entry.prefix))?.bring
}

/** The owners of `ids`, each once, in order: "the Compose daemon and llm-router". */
export function ownersOf(ids: readonly string[]): string {
  const titles = [...new Set(ids.map(functionOwner))]
  if (titles.length <= 1) return titles[0] ?? 'its worker'
  return `${titles.slice(0, -1).join(', ')} and ${titles[titles.length - 1]}`
}

/** What a waiting step says: who, and for which function. */
export function waitingNote(missing: readonly string[]): string {
  return `Waiting for ${ownersOf(missing)} to register ${missing.join(', ')}`
}

/** The error at the deadline: who never came, and how to bring them. */
export function notRegisteredMessage(missing: readonly string[]): string {
  const bring = missing.map(ownerBring).find(Boolean)
  const owners = new Set(missing.map(functionOwner)).size
  return `${missing.join(', ')} ${missing.length === 1 ? 'is' : 'are'} not registered: ${ownersOf(missing)} ${owners === 1 ? 'is' : 'are'} not running.${bring ? ` ${bring}` : ''}`
}

/**
 * Which of `ids` the engine does not list, in any namespace. Internal
 * functions (`judge::models::list`) count; the listing is asked for them.
 * An engine too old to list its functions answers nothing is missing: the
 * call itself will say.
 */
export async function missingFunctions(
  ids: readonly string[],
): Promise<string[]> {
  if (ids.length === 0) return []
  const client = await getIiiClient()
  const wanted = [...new Set(ids)]
  let listed: Set<string>
  try {
    const answers = await Promise.all(
      wanted.map((id) =>
        client.call<{ functions?: { function_id?: unknown }[] }>(
          FUNCTIONS_LIST_FN,
          { prefix: id, include_internal: true },
          { timeoutMs: LIST_TIMEOUT_MS },
        ),
      ),
    )
    listed = new Set<string>()
    answers.forEach((answer, index) => {
      // An answer without a list says nothing (an engine that does not
      // list, a proxy that trims): only a list that lacks the id counts.
      if (!Array.isArray(answer?.functions)) {
        listed.add(wanted[index])
        return
      }
      for (const row of answer.functions) {
        if (typeof row?.function_id === 'string') listed.add(row.function_id)
      }
    })
  } catch (error) {
    if (isFunctionNotFound(error)) return []
    throw error
  }
  return wanted.filter((id) => !listed.has(id))
}

export interface AwaitFunctionsOptions {
  /** Told who is being waited on, as it changes. */
  report?: (progress: { note: string }) => void
  signal?: { cancelled: boolean }
  timeoutMs?: number
}

/**
 * Resolve once every function in `ids` is registered. Immediate when they
 * already are (one registry read); otherwise observes the registry and reads
 * it again on each change, up to `timeoutMs`, then fails naming the worker
 * that never registered them.
 */
export async function awaitFunctions(
  ids: readonly string[],
  {
    report,
    signal,
    timeoutMs = FUNCTIONS_TIMEOUT_MS,
  }: AwaitFunctionsOptions = {},
): Promise<void> {
  // The common case, one read and no observer: everything is registered.
  let missing = await missingFunctions(ids)
  if (missing.length === 0) return
  report?.({ note: waitingNote(missing) })
  // Not yet: observe the registry, then read again (a registration between
  // the first read and the observers is caught by that second read).
  await waitForEvents<undefined>({
    handler: 'iii::console::functions',
    sources: [
      { function_id: FUNCTIONS_CHANGED_FN, capture: [] },
      { function_id: WORKERS_CHANGED_FN, capture: [] },
    ],
    check: async () => {
      missing = await missingFunctions(ids)
      if (missing.length === 0) return { value: undefined }
      report?.({ note: waitingNote(missing) })
      return null
    },
    timeoutMs,
    onTimeout: () => {
      throw new Error(notRegisteredMessage(missing))
    },
    silenceMs: FUNCTIONS_SILENCE_MS,
    signal,
  })
}
