/**
 * The names of the secrets the person has saved, for their own `$` menu. The
 * worker's list also says what a value looks like and where it lies: all that
 * is dropped here, before anything else can hold it.
 */

import { functionRegistered } from '@/lib/function-presence'
import { getIiiClient } from '@/lib/iii-client'
import { keptReference, keptReferences } from '@/lib/pasted-keys/store'

export interface SavedSecret {
  readonly name: string
  /** Where it is kept, in words. */
  readonly from: string
  /** Whether the card can hand it out, or its value has to be typed there. */
  readonly offered: boolean
}

/** The names a message can refer to; none when there is no list, whatever the reason. */
export async function savedSecrets(): Promise<SavedSecret[]> {
  try {
    if (!(await functionRegistered('secrets::list'))) return []
    const client = await getIiiClient()
    return namesOnly(
      await client.call<unknown>('secrets::list', {}, { timeoutMs: 10_000 }),
    )
  } catch {
    // What went wrong is not said: the menu has the other rows.
    return []
  }
}

function namesOnly(answer: unknown): SavedSecret[] {
  const found = new Map<string, SavedSecret>()
  const once = (answer as { once_from?: unknown } | null)?.once_from === true
  for (const row of rowsOf(answer)) {
    const { name, store, backend, location, created_by: worker } = row
    // One a worker made for itself is not the person's to give.
    if (typeof name !== 'string' || worker || !canRefer(name)) continue
    // In both places it is still one reference, and the vault is asked first.
    if (found.has(name) && store === 'env') continue
    // As the card decides it: a variable that isn't set has no place.
    const offered = once && (store !== 'env' || typeof location === 'string')
    found.set(name, { name, from: placeOf(store, backend), offered })
  }
  return [...found.values()]
}

function rowsOf(answer: unknown): Record<string, unknown>[] {
  const rows = (answer as { secrets?: unknown } | null)?.secrets
  return Array.isArray(rows)
    ? rows.filter((row) => typeof row === 'object' && row !== null)
    : []
}

function placeOf(store: unknown, backend: unknown): string {
  if (store === 'env') return 'Environment variable'
  if (backend === 'onepassword') return '1Password'
  return backend ? 'Kept by another worker' : 'Encrypted in iii'
}

/** A name of another form is left out, never changed into one that fits. */
function canRefer(name: string): boolean {
  const reference = keptReference(name)
  const [found] = keptReferences(reference)
  return found?.name === name && found.to === reference.length
}
