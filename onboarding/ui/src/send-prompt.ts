import type { Host } from '@iii-dev/console-ui'

type Chat = NonNullable<Host['chat']>

/** `sendInChat` of `@iii-dev/console-ui/chat`, handed in so that this runs in
 *  a plain Node test. */
type SendInChat = (chat: Chat, message: { sessionId: string; text: string }) => Promise<boolean>

/**
 * Send a step's prompt, and answer with the chat it went to: the tour's from
 * then on. `null` when that chat did not open and nothing was sent.
 *
 * A prompt with an `agent` starts a new chat under that profile, the way the
 * setup wizard's example prompts do. One without goes to the tour's chat, or
 * starts one under `tour.agent` when there is none any more.
 */
export async function sendPrompt(
  host: Pick<Host, 'iii' | 'chat'>,
  prompt: { text: string; agent?: string },
  tour: { chat: string | null; agent?: string },
  sendInChat: SendInChat,
): Promise<string | null> {
  const { chat } = host
  const startChat = chat?.startChat
  if (!startChat) {
    throw new Error('This console is too old to send a prompt for you. Type it in the chat instead.')
  }
  const { text } = prompt
  const inNewChat = async () => {
    const id = await startChat({ text, agent: prompt.agent ?? tour.agent })
    // The pane in front follows the active chat on its own; a pane that was
    // not leading (the operator last touched another one) is brought to the
    // new chat here, so the message is seen going.
    chat.selectConversation?.(id)
    return id
  }
  const sessionId = tour.chat
  if (prompt.agent || !sessionId) return inNewChat()
  // A chat that is open takes it, also one that is not stored yet.
  if (chat.compose?.({ sessionId, text, submit: true }) === 'composed') {
    chat.selectConversation?.(sessionId)
    return sessionId
  }
  // Asked before the chat is shown: its pane would stay empty.
  if (!(await canOpen(host, sessionId))) return inNewChat()
  return (await sendInChat(chat, { sessionId, text })) ? sessionId : null
}

/** Whether the chat is still there and not archived; yes when nobody can tell. */
async function canOpen(host: Pick<Host, 'iii'>, sessionId: string): Promise<boolean> {
  try {
    const found = await host.iii.call<{ meta?: { metadata?: { archived_at?: unknown } } } | null>('session::get', {
      session_id: sessionId,
    })
    return Boolean(found) && !found?.meta?.metadata?.archived_at
  } catch {
    return true
  }
}
