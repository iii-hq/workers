/** The words of a message on their way into the field. */
import { createSignal } from '@iii-dev/native-ui'
import { act, call } from './api'

/** `key` is that of the field: the conversation, or the message that the thread is about. The field takes it, once. */
export const [quoted, setQuoted] = createSignal<{ key: string; text: string } | null>(null)

export const quoteIn = (key: string, message: string) =>
  act(async () => {
    const { text } = await call<{ text: string }>('message::quote', { message })
    setQuoted({ key, text })
  })
