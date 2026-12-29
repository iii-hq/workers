import type { Notice } from './harness'

/**
 * What happened, in T3 Code's words. Nothing from the chat itself, and nothing
 * of what somebody sent: a locked screen shows it.
 */
export function noticeTitle({ kind, asks, chats, told }: Notice): string {
  switch (kind) {
    case 'told':
      return told?.byAgent
        ? 'A chat has something for you'
        : 'iii has something for you'
    case 'needs-you':
      if (asks === 'approval') return 'Approval needed'
      return asks === 'input' ? 'Input needed' : 'A chat needs you'
    case 'failed':
      return 'Chat failed'
    case 'limit':
      return 'Usage limit reached'
    case 'done':
      return chats ? `${chats.length} chats completed` : 'Chat completed'
  }
}

/** What its toast says: the words themselves, and from where. */
export function toastWords(
  notice: Notice,
  name: string | undefined,
): { title: string; description: string; from?: string } {
  const { told } = notice
  if (!told) return { title: noticeTitle(notice), description: name ?? '' }
  // It says that this is the name of a chat.
  const chat = name ? `the chat “${name}”` : undefined
  const from = told.byAgent
    ? `From ${chat ?? 'a chat'}`
    : chat
      ? `Says it’s from ${chat}`
      : 'From a program'
  return { title: told.title, description: told.text ?? '', from }
}

/** What a notice of the system says below its title, as far as the person lets it. */
export function systemWords(
  { told }: Notice,
  name: string | undefined,
  { showNames, showWords }: { showNames: boolean; showWords: boolean },
): string | undefined {
  if (told) return showWords ? told.title : undefined
  // As in a toast, it says that this is the name of a chat.
  return showNames && name ? `The chat “${name}”` : undefined
}

/**
 * The chat's name for a notice, from this console's own list. The one place
 * that decides it: whatever hides names in the console hides them here. A
 * notice of the system also shows on a locked screen, so there the person
 * decides (`showNames`).
 */
export function noticeName(
  { session_id, chats }: Pick<Notice, 'session_id' | 'chats'>,
  conversations: readonly { id: string; title: string }[],
): string | undefined {
  if (chats) return undefined
  const title = conversations.find(({ id }) => id === session_id)?.title
  // One without a title goes by its id, which says nothing here.
  return title && title !== session_id ? title : undefined
}
