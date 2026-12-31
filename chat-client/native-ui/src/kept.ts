/**
 * Words that the worker does not have, on this device: it did not take them, or has those that another machine wrote.
 * The app may be closed before it does. Nothing else of what somebody writes is kept here.
 */
import { iii } from '@iii-dev/native-ui'
import type { Place } from './api'

export interface Unsaved {
  conversation: string
  thread?: string | null
  text: string
}

const KEY = 'unsaved'
let team: string | undefined
let kept: Unsaved[] = []

const keyOf = (one: Unsaved) => one.thread ?? one.conversation

// Without a place to keep them they last as long as the app is open.
const store = () =>
  void (kept.length > 0 ? iii.storage.set(KEY, { team, kept } as never) : iii.storage.remove(KEY)).catch(() => {})

export function keep({ conversation, thread }: Pick<Place, 'conversation'> & Partial<Place>, text: string): void {
  const one = { conversation, thread, text }
  kept = [...kept.filter((other) => keyOf(other) !== keyOf(one)), one]
  store()
}

/** The worker has them now, or they are not wanted any more. */
export function drop(key: string): void {
  if (!kept.some((one) => keyOf(one) === key)) return
  kept = kept.filter((one) => keyOf(one) !== key)
  store()
}

/** What an app that was closed left of this team, once. Of another one nothing is read, and nothing stays. */
export async function leftOver(of: string): Promise<readonly Unsaved[]> {
  if (team === of) return []
  team = of
  const found = (await iii.storage.get(KEY).catch(() => null)) as { team?: unknown; kept?: unknown } | null
  if (team !== of || !found) return []
  kept = (found.team === of && Array.isArray(found.kept) ? found.kept : []).filter(
    (one) => typeof one?.conversation === 'string' && typeof one.text === 'string',
  )
  if (kept.length === 0) store()
  return kept
}

export function forgetKept(): void {
  team = undefined
  kept = []
  store()
}
