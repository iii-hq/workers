/**
 * Messages on their way out, per chat: out of the composer, and neither with
 * the harness nor back in the draft. While one is, its words are nowhere else,
 * so a window that lets go of the chat waits for it.
 */

/** A message that waits beside the draft until the composer can send. */
export interface HeldSend {
  text: string
  settled: () => void
}

/** With why the person has to act first, where nothing goes on by itself. */
const underWay = new Map<string, Map<symbol, string | undefined>>()
const waiting = new Map<string, Set<() => void>>()

/**
 * One more message is in no draft; call the answer once it has arrived
 * somewhere. `held` says what the person can do about one that waits for them.
 */
export function beginChatSend(chatId: string, held?: string): () => void {
  const send = Symbol(chatId)
  const sends = underWay.get(chatId) ?? new Map()
  underWay.set(chatId, sends.set(send, held))
  return () => {
    if (!sends.delete(send) || sends.size > 0) return
    underWay.delete(chatId)
    for (const wake of waiting.get(chatId) ?? []) wake()
  }
}

/** The chats with a message under way. */
export function chatsSending(): string[] {
  return [...underWay.keys()]
}

/** Why waiting is no use (for `chatId`, if given), in words for the person, or `null`. */
export function heldMessage(chatId?: string): string | null {
  for (const [id, sends] of underWay)
    if (chatId === undefined || id === chatId)
      for (const held of sends.values()) if (held) return held
  return null
}

/** Resolves to `true` once nothing is under way, `false` after `ms`. */
export async function chatSendsSettled(
  chatId: string,
  ms: number,
): Promise<boolean> {
  if (!underWay.has(chatId)) return true
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<false>((resolve) => {
    timer = setTimeout(() => resolve(false), ms)
  })
  const settled = async (): Promise<true> => {
    // One can set off the next (an edit that goes out after its original).
    while (underWay.has(chatId)) {
      await new Promise<void>((resolve) => {
        const wakes = waiting.get(chatId) ?? new Set()
        const wake = () => {
          wakes.delete(wake)
          resolve()
        }
        waiting.set(chatId, wakes.add(wake))
      })
    }
    return true
  }
  try {
    return await Promise.race([settled(), late])
  } finally {
    clearTimeout(timer)
  }
}
