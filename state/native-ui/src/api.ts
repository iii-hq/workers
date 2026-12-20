/**
 * The state worker's functions as the app uses them, the only module that
 * calls it. Every answer is read entry by entry: what does not have the shape
 * it should is skipped, never trusted and never fatal.
 */

import { IiiError, iii, type JsonObject } from '@iii-dev/native-ui'
import type { Scope } from './families'
import { readEvent, type StateEvent } from './feed'
import { isObject, type Json } from './json'
import type { Op, Written } from './save'
import type { Entry } from './shape'
import type { Watchers } from './watchers'

const CHANGED = 'state::on-changed'

export interface PageRead {
  entries: Entry[]
  /** Where the next page starts; null on the last one. */
  next: string | null
  /** Keys in the scope now (with the prefix, when there is one). */
  total: number
  /** Every change up to this place is in the answer; null: the worker does not say. */
  order: number | null
}

const countOf = (value: unknown): number => (typeof value === 'number' && value >= 0 ? value : 0)

async function read(asked: JsonObject): Promise<PageRead> {
  const answer = await iii.call('state::entries', asked)
  if (!isObject(answer) || !Array.isArray(answer.entries)) throw new Error('The answer could not be read')
  const entries = answer.entries.flatMap((item): Entry[] => {
    if (!isObject(item) || typeof item.key !== 'string') return []
    const omitted = typeof item.omitted_bytes === 'number' ? { omitted: { bytes: item.omitted_bytes } } : {}
    return [{ key: item.key, value: item.value ?? null, ...omitted }]
  })
  return {
    entries,
    next: typeof answer.next_cursor === 'string' ? answer.next_cursor : null,
    total: Math.max(countOf(answer.total), entries.length),
    order: typeof answer.order === 'number' ? answer.order : null,
  }
}

export const state = {
  async scopes(): Promise<Scope[]> {
    const answer = await iii.call('state::scopes', {})
    const list = isObject(answer) && Array.isArray(answer.scopes) ? answer.scopes : []
    return list.flatMap((item) =>
      isObject(item) && typeof item.name === 'string' ? [{ name: item.name, keys: countOf(item.keys) }] : [],
    )
  },

  /** `reverse`: the greatest keys first, the newest of keys that grow (`order-4822`, a time). */
  entries(
    scope: string,
    page: { cursor?: string | null; limit: number; prefix?: string; reverse?: boolean },
  ): Promise<PageRead> {
    return read({
      scope,
      limit: page.limit,
      ...(page.cursor != null ? { cursor: page.cursor } : {}),
      ...(page.prefix ? { prefix: page.prefix } : {}),
      ...(page.reverse ? { reverse: true } : {}),
    })
  },

  /**
   * These keys and no others, whatever the scope holds. The ones that are not
   * there are not in the answer: `state::get` says null for them, and for a
   * key that holds null too.
   */
  async some(scope: string, keys: readonly string[]): Promise<PageRead> {
    const page = await read({ scope, keys: [...keys] })
    // A worker that does not know the parameter answers the first page.
    if (page.entries.some((entry) => !keys.includes(entry.key))) throw new Error('This needs a newer state worker.')
    return page
  },

  /** One key; null when it is not there. */
  async read(scope: string, key: string): Promise<Entry | null> {
    return (await state.some(scope, [key])).entries[0] ?? null
  },

  async keys(scope: string): Promise<string[]> {
    const answer = await iii.call('state::list_keys', { scope })
    const list = isObject(answer) && Array.isArray(answer.keys) ? answer.keys : []
    return list.filter((key): key is string => typeof key === 'string')
  },

  async update(scope: string, key: string, ops: Op[]): Promise<Written> {
    const answer = await iii.call('state::update', { scope, key, ops: ops as unknown as Json })
    if (!isObject(answer)) throw new Error('The answer could not be read')
    const errors = Array.isArray(answer.errors) ? answer.errors : []
    return {
      before: answer.old_value ?? null,
      after: answer.new_value ?? null,
      errors: errors.map((e) => (isObject(e) && typeof e.message === 'string' ? e.message : 'an unknown error')),
    }
  },

  /** Writes a key that is not there yet; false when it is. */
  async create(scope: string, key: string, value: Json): Promise<boolean> {
    // To a compare-and-set, a key that holds null is not there.
    if (await state.read(scope, key)) return false
    const answer = await iii.call('state::compare-and-set', { scope, key, value })
    return isObject(answer) && answer.swapped === true
  },

  async watchers(scope: string, key: string): Promise<Watchers> {
    // Somebody waits for it with a finger on a switch.
    const answer = await iii.call('state::watchers', { scope, key }, { timeoutMs: 3000 })
    if (!isObject(answer) || !Array.isArray(answer.watchers)) throw new Error('The answer could not be read')
    const list = answer.watchers.flatMap((item) => {
      if (!isObject(item) || typeof item.target !== 'string') return []
      const label = typeof item.label === 'string' ? item.label : null
      const worker = typeof item.worker === 'string' && !label ? item.worker : null
      return [
        {
          name: label ?? item.target,
          worker: worker && !item.target.startsWith(`${worker}::`) ? worker : null,
          exact: item.exact === true,
        },
      ]
    })
    return { list, total: Math.max(countOf(answer.total), list.length) }
  },

  /** What the key held when it went; null also when it was not there. */
  async remove(scope: string, key: string): Promise<Json> {
    return (await iii.call('state::delete', { scope, key })) ?? null
  },
}

/** Every change the worker tells of, of one scope or key when asked. `ready` says whether it is heard. */
export function observe(
  only: { scope?: string; key?: string },
  heard: (event: StateEvent) => void,
): { off: () => void; ready: Promise<boolean> } {
  const filters = {
    ...(only.scope === undefined ? {} : { 'input.scope': { $eq: only.scope } }),
    ...(only.key === undefined ? {} : { 'input.key': { $eq: only.key } }),
  }
  const off = iii.on(CHANGED, Object.keys(filters).length ? { filters } : {}, (payload) => {
    const event = readEvent(payload)
    if (event) heard(event)
  })
  return {
    off,
    ready: off.ready.then(
      () => true,
      (err: unknown) => {
        iii.reportError(err)
        return false
      },
    ),
  }
}

/** Why a call failed, in the worker's words without its code, or in ours. */
export function readable(err: unknown): string {
  if (err instanceof IiiError) {
    if (err.code === 'timeout') return "The engine didn't answer in time."
    if (err.code === 'not_connected' || err.code === 'connection_lost') return 'The engine is not connected.'
    if (err.code === 'function_not_found') return 'This needs a newer state worker on the engine.'
  }
  const text = (err instanceof Error ? err.message : String(err)).replace(/^(?:[A-Za-z]+Error: )?[A-Z_]+: /, '').trim()
  return text || 'Something went wrong.'
}
