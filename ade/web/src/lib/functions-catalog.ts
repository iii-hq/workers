import { readListedFunctions } from '@/lib/engine-functions'
import type { FunctionEntry } from '@/lib/functions'

function parseFunctionsCatalogResponse(res: unknown): FunctionEntry[] {
  if (!res || typeof res !== 'object') return []
  const rows = (res as Record<string, unknown>).functions
  if (!Array.isArray(rows)) return []

  const out: FunctionEntry[] = []
  for (const raw of rows) {
    if (!raw || typeof raw !== 'object') continue
    const o = raw as Record<string, unknown>
    const id = typeof o.function_id === 'string' ? o.function_id : ''
    const description = typeof o.description === 'string' ? o.description : ''
    if (!id) continue
    out.push({ id, description })
  }
  return out
}

/** The functions the engine lists by default (no internal ones). */
export async function fetchFunctionsCatalog(): Promise<FunctionEntry[]> {
  return parseFunctionsCatalogResponse(await readListedFunctions())
}
