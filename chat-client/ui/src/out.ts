/** Who is taken out of a conversation is told so where they were in it, and what they were writing stays. */

import type { ChatEvent, Conversation } from './api'

/** The list without it comes right after they left. By then it is no news; much later it is. */
const JUST_LEFT = 30_000

/** Where this person left by themselves, on this page or another. Another machine says so only for open channels. */
export class Leaving {
  #at = new Map<string, number>()

  hear(event: ChatEvent, now = Date.now()): void {
    if (event.type !== 'messages') return
    if (event.messages.some((m) => m.mine && m.happened === 'left')) this.#at.set(event.conversation, now)
  }

  is(conversation: string, now = Date.now()): boolean {
    const at = this.#at.get(conversation)
    return at !== undefined && now - at < JUST_LEFT
  }
}

/** Those this person was taken out of, until they have seen it or are in one again. */
export function takenOut(
  out: readonly Conversation[],
  before: readonly Conversation[],
  now: readonly Conversation[],
  left: Pick<Leaving, 'is'>,
): readonly Conversation[] {
  const within = new Set(now.filter((c) => c.member).map((c) => c.id))
  const news = before.filter((c) => c.kind !== 'direct' && c.member && !within.has(c.id) && !left.is(c.id))
  const same = out.filter((c) => !within.has(c.id))
  return news.length === 0 && same.length === out.length ? out : [...same, ...news]
}
