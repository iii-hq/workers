/**
 * Keys pasted into a chat's draft, kept in this page's memory and nowhere
 * else: not in the saved draft, not in storage, not with a worker. A reload
 * forgets them, and the secret card then asks for the value as it always does.
 */

import { useCallback, useSyncExternalStore } from 'react'
import type { PastedLine } from './detect'

export interface PastedKey extends PastedLine {
  readonly id: number
}

interface Kept {
  readonly value: string
  readonly until: number
}

interface Chat {
  /** Chips above the draft: nobody has said yet what becomes of them. */
  readonly pending: readonly PastedKey[]
  /** Kept out of the chat, by name, until a card is saved with them. */
  readonly kept: ReadonlyMap<string, Kept>
}

/** As long as a value saved on a card is good for. */
export const KEPT_MS = 60 * 60 * 1000

const EMPTY: Chat = { pending: [], kept: new Map() }
const chats = new Map<string, Chat>()
const listeners = new Set<() => void>()
let lastId = 0
let sweep: ReturnType<typeof setTimeout> | undefined

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

function chatOf(sessionId: string): Chat {
  return chats.get(sessionId) ?? EMPTY
}

function change(sessionId: string, next: Partial<Chat>) {
  const chat = { ...chatOf(sessionId), ...next }
  if (chat.pending.length === 0 && chat.kept.size === 0) {
    chats.delete(sessionId)
  } else chats.set(sessionId, chat)
  for (const listener of [...listeners]) listener()
}

/** Forgets what has been kept for an hour, and comes back for the rest. */
function sweepKept() {
  clearTimeout(sweep)
  const now = Date.now()
  let next = Number.POSITIVE_INFINITY
  for (const [sessionId, { kept }] of [...chats]) {
    const left = [...kept].filter(([, { until }]) => until > now)
    if (left.length < kept.size) change(sessionId, { kept: new Map(left) })
    for (const [, { until }] of left) next = Math.min(next, until)
  }
  if (next < Number.POSITIVE_INFINITY) sweep = setTimeout(sweepKept, next - now)
}

export function usePastedKeys(sessionId: string): Chat {
  return useSyncExternalStore(
    subscribe,
    useCallback(() => chatOf(sessionId), [sessionId]),
    () => EMPTY,
  )
}

export function addPastedKeys(sessionId: string, keys: readonly PastedLine[]) {
  const pending = [...chatOf(sessionId).pending]
  for (const key of keys) {
    // Pasted twice, it is still one key. One key under two names is two: both
    // names have been taken out of the text.
    const named = key.text.trim() !== key.value
    const twice = pending.some(
      ({ name, value }) => value === key.value && (!named || name === key.name),
    )
    if (twice) continue
    lastId += 1
    pending.push({ ...key, id: lastId })
  }
  change(sessionId, { pending })
}

export function removePastedKey(sessionId: string, id: number) {
  const { pending } = chatOf(sessionId)
  change(sessionId, { pending: pending.filter((key) => key.id !== id) })
}

export function renamePastedKey(sessionId: string, id: number, name: string) {
  const { pending } = chatOf(sessionId)
  change(sessionId, {
    pending: pending.map((key) => (key.id === id ? { ...key, name } : key)),
  })
}

/** The key with this id stands for its name; an earlier one of it goes. */
export function replaceWithPastedKey(sessionId: string, id: number) {
  const { pending, kept } = chatOf(sessionId)
  const name = pending.find((key) => key.id === id)?.name
  if (name === undefined) return
  const left = new Map(kept)
  left.delete(name)
  change(sessionId, {
    pending: pending.filter((key) => key.id === id || key.name !== name),
    kept: left,
  })
}

/** Names that stand for more than one key: nobody could tell which is meant. */
export function doubledNames({ pending, kept }: Chat): ReadonlySet<string> {
  const seen = new Map([...kept].map(([name, { value }]) => [name, value]))
  const doubled = new Set<string>()
  for (const { name, value } of pending) {
    if (seen.has(name) && seen.get(name) !== value) doubled.add(name)
    seen.set(name, value)
  }
  return doubled
}

/**
 * Keeps every pending key out of the chat; answers their names. The caller
 * asks first which of two is meant (`doubledNames`).
 */
export function keepPastedKeys(sessionId: string): string[] {
  const chat = chatOf(sessionId)
  const kept = new Map(chat.kept)
  const until = Date.now() + KEPT_MS
  for (const { name, value } of chat.pending) kept.set(name, { value, until })
  change(sessionId, { pending: [], kept })
  sweepKept()
  return chat.pending.map(({ name }) => name)
}

/** Keeps one secret that was entered for it, not pasted into the draft. */
export function keepSecret(sessionId: string, name: string, value: string) {
  const kept = new Map(chatOf(sessionId).kept)
  kept.set(name, { value, until: Date.now() + KEPT_MS })
  change(sessionId, { kept })
  sweepKept()
}

/** The kept keys among `names`, by name. */
export function keptValues(
  sessionId: string,
  names: readonly string[],
): Record<string, string> {
  sweepKept()
  const { kept } = chatOf(sessionId)
  return Object.fromEntries(
    names.flatMap((name) => {
      const key = kept.get(name)
      return key ? [[name, key.value]] : []
    }),
  )
}

export function forgetKept(sessionId: string, names: readonly string[]) {
  const { kept } = chatOf(sessionId)
  const left = [...kept].filter(([name]) => !names.includes(name))
  if (left.length < kept.size) change(sessionId, { kept: new Map(left) })
}

/** What the message carries in place of a key. */
export function keptReference(name: string): string {
  return `${name} (a secret kept out of this chat: when a command needs it, ask with harness::ask::secret and name the field ${name})`
}

const escaped = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
const [, BETWEEN, AFTER] = keptReference('\n').split('\n')
const REFERENCE = new RegExp(
  `(?<![A-Za-z0-9_])([A-Z_][A-Z0-9_]{0,31})${escaped(BETWEEN)}\\1${escaped(AFTER)}`,
  'g',
)

export interface KeptReference {
  readonly name: string
  readonly from: number
  readonly to: number
}

/**
 * Where `text` refers to a kept secret, whole and with one name in both places.
 * Anybody can write that sentence: it says that a name stands there, not that
 * a secret of that name is kept.
 */
export function keptReferences(text: string): KeptReference[] {
  return [...text.matchAll(REFERENCE)].map((found) => ({
    name: found[1],
    from: found.index,
    to: found.index + found[0].length,
  }))
}

/** `text` with only the name where it refers to a kept secret, as its chip reads. */
export function referencesAsNames(text: string): string {
  return keptReferences(text).reduceRight(
    (rest, { name, from, to }) => rest.slice(0, from) + name + rest.slice(to),
    text,
  )
}
