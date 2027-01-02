import {
  getConfiguration,
  setConfiguration,
} from '@/pages/Configuration/tabs/WorkersTab/api'
import type { ModelId } from '@/types/chat'
import { checkEntry, partEntries } from './part-entries'

type Pair = { harness: string; model: ModelId }
export type Models = Map<string, Pair>
export type Copy = { hidden: Models; hide: Models; show: Models }
export const ENTRY = partEntries.hiddenModels
const LIMIT = 8192

export function valid(id: unknown, limit: number): id is string {
  return typeof id === 'string' && /\S/.test(id) && [...id].length <= limit
}

export function key({ harness, model }: Pair) {
  return JSON.stringify([harness, model])
}

// Reject a broken list as a whole. Saving a partial read would drop the rest.
export function list(value: unknown, limit = LIMIT): Models {
  const result: Models = new Map()
  if (Array.isArray(value) && value.length <= limit) {
    for (const pair of value) {
      if (
        !valid(pair?.harness, 128) ||
        !valid(pair.model, 512) ||
        Object.keys(pair).length !== 2
      )
        break
      result.set(key(pair), pair)
    }
    if (result.size === value.length) return result
  }
  throw new Error('Invalid hidden models')
}

function apply(before: Models, { hide, show }: Copy) {
  const next = new Map(before)
  for (const id of show.keys()) next.delete(id)
  for (const [id, pair] of hide) next.set(id, pair)
  return next
}

function same(a: Models, b: Models) {
  return a.size === b.size && [...a.keys()].every((id) => b.has(id))
}

// A whole-list set returns the value it replaced. Keep any intervening
// changes in the browser too, in case we go offline before the next read.
function recover(before: Models, replaced: Models, copy: Copy) {
  const { hide, show } = copy
  for (const [id, pair] of replaced) {
    if (!before.has(id) && !show.has(id)) hide.set(id, pair)
  }
  for (const [id, pair] of before) {
    if (!replaced.has(id) && !hide.has(id)) show.set(id, pair)
  }
  return { ...copy, hidden: apply(replaced, copy) }
}

export async function syncHiddenModels(
  read: () => Copy | undefined,
  remember: (copy: Copy) => void,
) {
  await checkEntry(ENTRY)
  for (let attempt = 0; attempt <= 3; attempt++) {
    const before = list(await getConfiguration(ENTRY))
    // Include clicks that arrived during the read, even on a retry.
    const copy = read()
    if (!copy) return
    const next = apply(before, copy)
    if (same(before, next)) {
      remember({ hidden: before, hide: new Map(), show: new Map() })
      return
    }
    if (next.size > LIMIT || attempt === 3)
      throw new Error('Hidden models still pending')
    const { old_value } = await setConfiguration({
      id: ENTRY,
      value: [...next.values()],
    })
    const replaced = list(old_value)
    if (!same(before, replaced)) {
      const latest = read()
      if (latest) remember(recover(before, replaced, latest))
    }
    // Read again even after a successful set: another browser may have won.
  }
}
