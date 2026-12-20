/**
 * The state worker's functions as the app uses them, the only module that
 * calls it. Every answer is read entry by entry: what does not have the shape
 * it should is skipped, never trusted and never fatal.
 */

import { IiiError, iii } from '@iii-dev/native-ui'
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
}

const countOf = (value: unknown): number => (typeof value === 'number' && value >= 0 ? value : 0)

export const state = {
  async scopes(): Promise<Scope[]> {
    const answer = await iii.call('state::scopes', {})
    const list = isObject(answer) && Array.isArray(answer.scopes) ? answer.scopes : []
    return list.flatMap((item) =>
      isObject(item) && typeof item.name === 'string' ? [{ name: item.name, keys: countOf(item.keys) }] : [],
    )
  },

  async entries(scope: string, page: { cursor?: string | null; limit: number; prefix?: string }): Promise<PageRead> {
    const answer = await iii.call('state::entries', {
      scope,
      limit: page.limit,
      ...(page.cursor != null ? { cursor: page.cursor } : {}),
      ...(page.prefix ? { prefix: page.prefix } : {}),
    })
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
    }
  },

  /**
   * One key; null when it is not there. `state::get` answers null for a key
   * that holds null too: the first key that starts with its name is the key itself.
   */
  async read(scope: string, key: string): Promise<Entry | null> {
    const { entries } = await state.entries(scope, { prefix: key, limit: 1 })
    return entries[0]?.key === key ? entries[0] : null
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
