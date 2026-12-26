/** What the windows of one browser say to each other (`lib/chat-windows.ts`). */

import type { DraftNews } from '@/hooks/lib/draft-sync'

export type ChatWindowMessage =
  /** About a chat's draft, wherever it is; checked by who hears it (`isDraftNews`). */
  | { type: 'draft'; news: DraftNews }
  /** Which chats are in windows of their own? */
  | { type: 'who' }
  | { type: 'start' | 'here' | 'gone'; id: string; from: string }
  /** Asked again until the chat is back: an answer says "still at it". */
  | { type: 'give-back'; id: string }
  | { type: 'giving-back'; id: string }
  /** No answer: the chat is shown elsewhere now. */
  | { type: 'taken'; id: string }
  | { type: 'kept'; id: string; from: string; reason: string }
  | { type: 'who-is-main'; from: string }
  | { type: 'main'; to: string; from: string; focusedAt: number }
  /** `target` is checked by whoever shows it (`parseTarget`). */
  | { type: 'show'; to: string; target: unknown }
