import { flushSync } from 'react-dom'

/**
 * The text in every composer this tab has touched, by chat. The chat list
 * marks chats with something unsent from here, so typing never redraws the
 * conversation store. A chat without an entry holds what it was loaded with.
 */
const texts = new Map<string, string>()
const listeners = new Set<() => void>()

/** Record a composer's text; `undefined` forgets the chat. */
export function publishLiveDraft(id: string, text: string | undefined): void {
  if (texts.get(id) === text) return
  if (text === undefined) texts.delete(id)
  else texts.set(id, text)
  for (const listener of listeners) listener()
}

const refills = new Map<string, Set<() => void>>()

/** A composer that has to show new words when its draft is replaced. */
export function onDraftReplaced(id: string, refill: () => void): () => void {
  const all = refills.get(id) ?? new Set()
  refills.set(id, all.add(refill))
  return () => {
    all.delete(refill)
    if (all.size === 0) refills.delete(id)
  }
}

/**
 * The text changed from outside its composer: the open ones follow, at once. A
 * key pressed before they did would save the old text over the new one. Not
 * from an effect or while drawing.
 */
export function replaceLiveDraft(id: string, text: string | undefined): void {
  publishLiveDraft(id, text)
  flushSync(() => {
    for (const refill of refills.get(id) ?? []) refill()
  })
}

export function liveDraftText(id: string): string | undefined {
  return texts.get(id)
}

export function subscribeLiveDrafts(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}
