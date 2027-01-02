/**
 * Functions whose producers marked them `trace_hidden: true` in their
 * registration metadata (see workers/docs/sops/trace-hidden-functions.md):
 * dispatch machinery and per-turn bookkeeping (session/context managers,
 * `harness::turn`) whose spans would drown trace timelines. The traces
 * page hides these span groups BY DEFAULT; users can unhide them from the
 * funnel menu, and that override persists (`traces.spanFilters.shownGroups`).
 *
 * The list is read with `include_internal: true`: internal plumbing is
 * exactly what tends to be tagged.
 */

import type { EngineConnect } from './engine'

const FUNCTIONS_LIST_RPC = 'engine::functions::list'

export const EMPTY_HIDDEN_IDS: ReadonlySet<string> = new Set()

const REMEMBERED_KEY = 'iii.traces.hiddenFunctions'

/**
 * The ids found last time in this browser. A host may answer late (the
 * function list is large), and until then these groups should not show up
 * only to go away again.
 */
export function rememberedHiddenIds(): ReadonlySet<string> | undefined {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(REMEMBERED_KEY) ?? '')
    if (Array.isArray(ids))
      return new Set(ids.filter((id) => typeof id === 'string'))
  } catch {
    // no storage, or nothing in it: the first answer decides
  }
  return undefined
}

export function rememberHiddenIds(ids: ReadonlySet<string>): void {
  try {
    localStorage.setItem(REMEMBERED_KEY, JSON.stringify([...ids]))
  } catch {
    // no storage: nothing to remember
  }
}

function parseTraceHiddenIds(res: unknown): ReadonlySet<string> {
  if (!res || typeof res !== 'object') return EMPTY_HIDDEN_IDS
  const rows = (res as Record<string, unknown>).functions
  if (!Array.isArray(rows)) return EMPTY_HIDDEN_IDS

  const out = new Set<string>()
  for (const raw of rows) {
    if (!raw || typeof raw !== 'object') continue
    const o = raw as Record<string, unknown>
    const id = typeof o.function_id === 'string' ? o.function_id : ''
    if (!id) continue
    const metadata = o.metadata
    if (!metadata || typeof metadata !== 'object') continue
    if ((metadata as Record<string, unknown>).trace_hidden === true) out.add(id)
  }
  return out
}

/**
 * Same ids, whatever the Set instances. A refetch parses a fresh Set even
 * when nothing changed: callers that key memos (and the span-filter verdict
 * caches) on the set's identity use this to keep the old instance.
 */
export function sameHiddenIdSet(
  previous: ReadonlySet<string> | undefined,
  next: ReadonlySet<string>,
): boolean {
  if (!previous || previous.size !== next.size) return false
  for (const id of next) if (!previous.has(id)) return false
  return true
}

/**
 * Function ids registered with `trace_hidden: true`. On any failure the ones
 * found last time, or none: the traces page then hides nothing by default.
 */
export async function fetchTraceHiddenFunctionIds(
  connect: EngineConnect,
  listFunctions: () => Promise<unknown> = async () =>
    (await connect()).call(FUNCTIONS_LIST_RPC, { include_internal: true }),
): Promise<ReadonlySet<string>> {
  try {
    const answer = await listFunctions()
    const ids = parseTraceHiddenIds(answer)
    if (Array.isArray((answer as { functions?: unknown } | null)?.functions))
      rememberHiddenIds(ids)
    return ids
  } catch {
    return rememberedHiddenIds() ?? EMPTY_HIDDEN_IDS
  }
}
