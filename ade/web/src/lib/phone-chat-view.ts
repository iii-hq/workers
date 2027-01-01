const KEY = 'iii-chat-phone-view'

export type PhoneChatView = 'list' | 'chat'

const keyFor = (paneKey: string | undefined) => `${KEY}:${paneKey ?? 'chat'}`

/**
 * Which of the chat's two phone screens a pane showed, per browser tab. A
 * phone drops a page in the background and loads it again on return: the
 * reader gets the chat they had open, and a first visit gets the list.
 */
export function loadPhoneChatView(paneKey: string | undefined): PhoneChatView {
  try {
    return window.sessionStorage.getItem(keyFor(paneKey)) === 'chat'
      ? 'chat'
      : 'list'
  } catch {
    return 'list'
  }
}

export function savePhoneChatView(
  paneKey: string | undefined,
  view: PhoneChatView,
): void {
  try {
    window.sessionStorage.setItem(keyFor(paneKey), view)
  } catch {
    // best-effort
  }
}
