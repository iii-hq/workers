import { useCallback, useSyncExternalStore } from 'react'
import type { PastedLine } from './detect'

export interface KeyChip {
  readonly id: number
  readonly name: string
}

export interface PastedKey extends KeyChip {
  readonly ending: string
}

interface Chat {
  readonly pending: readonly PastedKey[]
  readonly kept: readonly KeyChip[]
}

export const KEPT_MS = 60 * 60 * 1000
const EMPTY: Chat = { pending: [], kept: [] }
const chats = new Map<string, Chat>()
// Only the chips go into React snapshots. Removing a chip releases its value.
type StoredKey = { value: string } & ({ text: string } | { until: number })
const values = new Map<number, StoredKey>()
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

export function usePastedKeys(sessionId: string): Chat {
  return useSyncExternalStore(
    subscribe,
    useCallback(() => chatOf(sessionId), [sessionId]),
    () => EMPTY,
  )
}

function remember(name: string, key: StoredKey): KeyChip {
  const id = ++lastId
  values.set(id, key)
  return { id, name }
}

function change(sessionId: string, next: Partial<Chat>) {
  const previous = chatOf(sessionId)
  const chat = { ...previous, ...next }
  const ids = new Set([...chat.pending, ...chat.kept].map((key) => key.id))
  for (const { id } of [...previous.pending, ...previous.kept]) {
    if (!ids.has(id)) values.delete(id)
  }
  if (ids.size === 0) chats.delete(sessionId)
  else chats.set(sessionId, chat)
  for (const listener of [...listeners]) listener()
}

function sweepKeys() {
  clearTimeout(sweep)
  const now = Date.now()
  let next = Number.POSITIVE_INFINITY
  function current({ id }: KeyChip) {
    const key = values.get(id)
    if (!key || !('until' in key) || key.until <= now) return false
    next = Math.min(next, key.until)
    return true
  }
  for (const [sessionId, chat] of chats) {
    const kept = chat.kept.filter(current)
    if (kept.length !== chat.kept.length) change(sessionId, { kept })
  }
  if (Number.isFinite(next)) sweep = setTimeout(sweepKeys, next - now)
}

export function addPastedKeys(sessionId: string, keys: readonly PastedLine[]) {
  const pending = [...chatOf(sessionId).pending]
  for (const key of keys) {
    const named = key.text.trim() !== key.value
    const twice = pending.some(
      ({ name, id }) =>
        values.get(id)?.value === key.value && (!named || name === key.name),
    )
    if (twice) continue
    pending.push({
      ...remember(key.name, { value: key.value, text: key.text }),
      ending: key.value.slice(-4),
    })
  }
  change(sessionId, { pending })
}

export function takePastedText(sessionId: string, id: number) {
  if (!chatOf(sessionId).pending.some((key) => key.id === id)) return
  const key = values.get(id)
  if (!key || !('text' in key)) return
  removePastedKey(sessionId, id)
  return key.text
}

export function removePastedKey(sessionId: string, id: number) {
  const { pending, kept } = chatOf(sessionId)
  change(sessionId, {
    pending: pending.filter((key) => key.id !== id),
    kept: kept.filter((key) => key.id !== id),
  })
}

export function renamePastedKey(sessionId: string, id: number, name: string) {
  const { pending } = chatOf(sessionId)
  change(sessionId, {
    pending: pending.map((key) => (key.id === id ? { ...key, name } : key)),
  })
}

export function replaceWithPastedKey(sessionId: string, id: number) {
  const { pending, kept } = chatOf(sessionId)
  const name = pending.find((key) => key.id === id)?.name
  if (name === undefined) return
  change(sessionId, {
    pending: pending.filter((key) => key.id === id || key.name !== name),
    kept: kept.filter((key) => key.name !== name),
  })
}

export function doubledNames({ pending, kept }: Chat): ReadonlySet<string> {
  const seen = new Map<string, string>()
  const doubled = new Set<string>()
  for (const { name, id } of [...kept, ...pending]) {
    const value = values.get(id)?.value
    if (value === undefined) continue
    if (seen.has(name) && seen.get(name) !== value) doubled.add(name)
    seen.set(name, value)
  }
  return doubled
}

export function keepPastedKeys(sessionId: string): string[] {
  sweepKeys()
  const chat = chatOf(sessionId)
  if (doubledNames(chat).size > 0) return []
  const kept = new Map(chat.kept.map((key) => [key.name, key]))
  const until = Date.now() + KEPT_MS
  for (const { name, id } of chat.pending) {
    const key = values.get(id)
    if (!key) continue
    values.set(id, { value: key.value, until })
    kept.set(name, { name, id })
  }
  change(sessionId, { pending: [], kept: [...kept.values()] })
  sweepKeys()
  return chat.pending.map(({ name }) => name)
}

export function keepSecret(sessionId: string, name: string, value: string) {
  const kept = chatOf(sessionId).kept.filter((key) => key.name !== name)
  const key = remember(name, { value, until: Date.now() + KEPT_MS })
  change(sessionId, { kept: [...kept, key] })
  sweepKeys()
}

export function fillKeptKey(
  sessionId: string,
  id: number,
  fill: (value: string) => boolean,
): boolean {
  sweepKeys()
  if (!chatOf(sessionId).kept.some((key) => key.id === id)) return false
  const key = values.get(id)
  if (!key || !fill(key.value)) return false
  removePastedKey(sessionId, id)
  return true
}

export function keptReference(name: string): string {
  return `${name} (a secret kept out of this chat: when it is needed, ask for it with secrets::form::ask and label the field ${name})`
}

export const joinsReference = (text: string) => /[A-Za-z0-9_]$/.test(text)
