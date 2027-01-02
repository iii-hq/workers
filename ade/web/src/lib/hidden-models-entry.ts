import {
  getConfiguration,
  setConfiguration,
} from '@/pages/Configuration/tabs/WorkersTab/api'
import type { ModelId } from '@/types/chat'
import { checkEntry, partEntries } from './part-entries'

export type Pair = { harness: string; model: ModelId }
export type Models = Map<string, Pair>
export type Changes = { hide: Models; show: Models }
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

// A whole-list set returns the value it replaced. Carry forward any edits
// made between our read and write, except on models we explicitly changed.
function recover(before: Models, replaced: Models, { hide, show }: Changes) {
  for (const [id, pair] of replaced) {
    if (!before.has(id) && !show.has(id)) hide.set(id, pair)
  }
  for (const [id, pair] of before) {
    if (!replaced.has(id) && !hide.has(id)) show.set(id, pair)
  }
}

export async function syncHiddenModels(
  copy: Changes,
  unchanged: () => boolean,
) {
  await checkEntry(ENTRY)
  const hide = new Map(copy.hide)
  const show = new Map(copy.show)
  for (let attempt = 0; attempt <= 3; attempt++) {
    const before = list(await getConfiguration(ENTRY))
    if (!unchanged()) return
    const next = new Map(before)
    for (const id of show.keys()) next.delete(id)
    for (const [id, pair] of hide) next.set(id, pair)
    if (
      next.size === before.size &&
      [...next.keys()].every((id) => before.has(id))
    ) {
      return before
    }
    if (next.size > LIMIT || attempt === 3) return
    const { old_value } = await setConfiguration({
      id: ENTRY,
      value: [...next.values()],
    })
    recover(before, list(old_value), { hide, show })
    // Read again even after a successful set: another browser may have won.
  }
}
