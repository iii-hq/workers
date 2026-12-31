/**
 * Words that the worker did not take, on this device until it does: the app may be closed before. Nothing else of what
 * somebody writes is kept here.
 */
import { iii } from '@iii-dev/native-ui'
import type { DraftItem } from './api'

export interface Unsaved {
  conversation: string
  thread?: string
  text: string
  at: number
}

const KEY = 'unsaved'
let team: string | undefined
let kept: Unsaved[] = []

const same = (a: Pick<Unsaved, 'conversation' | 'thread'>, b: Pick<Unsaved, 'conversation' | 'thread'>) =>
  a.conversation === b.conversation && (a.thread ?? null) === (b.thread ?? null)

// Without a place to keep them they last as long as the app is open.
const store = () =>
  void (kept.length > 0 ? iii.storage.set(KEY, { team, kept } as never) : iii.storage.remove(KEY)).catch(() => {})

/** Null: the worker has them now. */
export function keep(of: Pick<Unsaved, 'conversation' | 'thread'>, text: string | null): void {
  if (text === null && !kept.some((one) => same(one, of))) return
  kept = kept.filter((one) => !same(one, of))
  if (text !== null) kept.push({ ...of, text, at: Date.now() })
  store()
}

/** What an app that was closed left of this team, once. Of another one nothing is read, and nothing stays. */
export async function leftOver(of: string): Promise<readonly Unsaved[]> {
  if (team === of) return []
  team = of
  const found = (await iii.storage.get(KEY).catch(() => null)) as { team?: unknown; kept?: unknown } | null
  if (team !== of || !found) return []
  kept = (found.team === of && Array.isArray(found.kept) ? found.kept : []).filter(
    (one) => typeof one?.conversation === 'string' && typeof one.text === 'string' && typeof one.at === 'number',
  )
  if (kept.length === 0) store()
  return kept
}

export function forgetKept(): void {
  team = undefined
  kept = []
  store()
}

/** The words here and those that the worker has, which another machine may have written since: none are lost. */
export function joined(here: Unsaved, there: Pick<DraftItem, 'text' | 'at'> | undefined): string {
  if (!there || there.at <= here.at || here.text.startsWith(there.text)) return here.text
  return there.text.startsWith(here.text) ? there.text : `${here.text}\n${there.text}`
}
