/**
 * What this tab already knows about mentioned items, live. A resolved mention
 * is cached for a minute and read once per pill, so a chat renamed meanwhile
 * kept its old title everywhere it was mentioned. The surface that holds the
 * items (the conversations provider, for `@session`) publishes them here, and
 * every reader of that mention shows the published fields over the cached
 * ones. One that leaves the published set falls back to the provider's answer.
 */

import type { MentionView } from './types'

/** The fields a publisher knows better than the provider's last answer. */
export type LiveMentionView = Pick<MentionView, 'label' | 'open'>

const published = new Map<string, ReadonlyMap<string, LiveMentionView>>()
const listeners = new Set<() => void>()

export function subscribeLiveMentionViews(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** Stable while the item's label is: only a rename renders a reader again. */
export function getLiveMentionView(
  name: string,
  id: string,
): LiveMentionView | undefined {
  return published.get(name)?.get(id)
}

/** Replace what is known of one provider's items; empty clears it. */
export function publishLiveMentionViews(
  name: string,
  views: ReadonlyMap<string, LiveMentionView>,
): void {
  const before = published.get(name)
  let changed = (before?.size ?? 0) !== views.size
  const next = new Map<string, LiveMentionView>()
  for (const [id, view] of views) {
    const held = before?.get(id)
    if (held?.label === view.label) {
      next.set(id, held)
      continue
    }
    next.set(id, view)
    changed = true
  }
  if (!changed) return
  published.set(name, next)
  for (const listener of [...listeners]) listener()
}

/** What a chat with this title goes by: session-manager's own words. */
export function chatLabel(title: string): string {
  return title.trim() || 'Untitled session'
}

/** The chats a client holds, as `@session` views under their current titles. */
export function chatMentionViews(
  chats: readonly {
    id: string
    title: string
    draft?: boolean
    /** `title` is stored, not a stand-in. */
    serverTitled?: boolean
  }[],
): ReadonlyMap<string, LiveMentionView> {
  const views = new Map<string, LiveMentionView>()
  for (const chat of chats) {
    // An unsent chat is nobody's target yet.
    if (chat.draft) continue
    // A chat that was just created goes by its id until its title is read.
    const untitled = chat.title === chat.id && !chat.serverTitled
    views.set(chat.id, {
      label: chatLabel(untitled ? '' : chat.title),
      open: { session: chat.id },
    })
  }
  return views
}
