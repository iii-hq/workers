/**
 * The name an engine keeps for itself, one entry in its `configuration`, so
 * that every device that opens it calls it the same. A name somebody typed in
 * one browser stays there and goes before it (`lib/engines.ts`).
 */

import { useSyncExternalStore } from 'react'
import { noteGivenName } from './engines'
import { getIiiClient } from './iii-client'
import { subscribeObserved } from './observe-events'

const ENTRY = 'console-engine-name'
export const ENGINE_NAME_MAX = 64

type Call = (
  function_id: string,
  payload: { id: string; raw?: boolean },
) => Promise<unknown>

/** Whatever an engine says, it is one short line of plain text here. */
export function parseEngineName(value: unknown): string | null {
  if (typeof value !== 'string') return null
  const text = value
    // Line breaks, and marks that turn the text around them.
    .replace(
      /[\p{Cc}\p{Zl}\p{Zp}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]+/gu,
      ' ',
    )
    .trim()
  return [...text].slice(0, ENGINE_NAME_MAX).join('').trim() || null
}

/** `null` when it has none; rejects where the entry isn't the console's. */
export async function readEngineName(call: Call): Promise<string | null> {
  const entry = (await call('configuration::schema', { id: ENTRY })) as {
    metadata?: { iii_console?: unknown } | null
  } | null
  if (entry?.metadata?.iii_console !== 'engine-name')
    throw new Error('This engine keeps no name.')
  const { value } = (await call('configuration::get', {
    id: ENTRY,
    // As it was typed: `${HOME}` in a name is no variable.
    raw: true,
  })) as {
    value?: unknown
  }
  return parseEngineName(value)
}

/** Whether the engine this page is on keeps a name. */
let keeps = false
const listeners = new Set<() => void>()

export function useKeepsName(): boolean {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => keeps,
    () => false,
  )
}

function setKeeps(next: boolean) {
  keeps = next
  for (const listener of [...listeners]) listener()
}

/** Follows the name of the engine this page is on, `id` in this browser. */
export function followEngineName(id: string): () => void {
  let closed = false
  let dispose = () => {}
  const read = async () => {
    try {
      const client = await getIiiClient()
      const name = await readEngineName((fn, payload) =>
        client.call(fn, payload),
      )
      if (closed) return
      noteGivenName(id, name)
      setKeeps(true)
    } catch {
      // Away, or an older ADE: what was read last stays.
    }
  }
  void read()
  void subscribeObserved(
    'configuration::on-updated',
    {
      filters: {
        'input.id': ENTRY,
        'input.event_type': {
          $in: ['configuration:registered', 'configuration:updated'],
        },
      },
    },
    () => void read(),
  ).then(
    (off) => {
      if (closed) off()
      else {
        dispose = off
        // What changed while it was on its way.
        void read()
      }
    },
    () => {},
  )
  return () => {
    closed = true
    dispose()
    setKeeps(false)
  }
}

/** Gives the engine this page is on a name for every device; empty takes it away. */
export async function nameForEveryone(id: string, name: string): Promise<void> {
  const value = parseEngineName(name)
  const client = await getIiiClient()
  await client.call('configuration::set', { id: ENTRY, value })
  noteGivenName(id, value)
}
