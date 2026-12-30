import { type Accessor, batch, createSignal, iii, onCleanup, onMount } from '@iii-dev/native-ui'
import { merge, withEvent } from '../../ui/src/order'
import type { Message, MessagePage } from './api'
import { call, hear, say } from './api'

export interface Talk {
  messages: Accessor<readonly Message[]>
  loading: Accessor<boolean>
  error: Accessor<string | null>
  /** Where what is new to the person begins: the `seq` of the last one they had read. */
  newAfter: Accessor<number>
  typing: Accessor<string | null>
  load: () => Promise<void>
  older: () => Promise<void>
}

const lastSeq = (messages: readonly Message[]) => messages.reduce((most, m) => Math.max(most, m.seq), 0)

/** The messages of a conversation, or of one thread in it, kept up to date while the page lives. */
export function useTalk(conversation: string, root: string | null, seen: number): Talk {
  const [messages, setMessages] = createSignal<readonly Message[]>([])
  const [loading, setLoading] = createSignal(true)
  const [error, setError] = createSignal<string | null>(null)
  const [newAfter, setNewAfter] = createSignal(seen)
  const [typing, setTyping] = createSignal<string | null>(null)
  let moreBefore = false
  let asking = false
  let quiet: ReturnType<typeof setTimeout> | undefined

  const read = () => {
    if (!iii.env.visible) return
    const last = lastSeq(messages())
    if (last === 0) return
    void (
      root ? call('thread::read', { message: root }) : call('conversation::read', { conversation, seq: last })
    ).catch(() => {})
  }

  const load = async () => {
    try {
      if (root) {
        const got = await call<{ message: Message | null; replies: Message[]; seen: number }>('thread::get', {
          message: root,
        })
        // Where the line stands is decided once: it does not move while the person looks.
        if (newAfter() === 0) setNewAfter(got.seen ?? 0)
        setMessages(got.message ? [got.message, ...got.replies] : [])
      } else {
        const got = await call<MessagePage>('message::list', { conversation, limit: 50 })
        moreBefore = got.more_before
        setMessages(got.messages)
      }
      setError(null)
      read()
    } catch (e) {
      setError(say(e))
    } finally {
      setLoading(false)
    }
  }

  const older = async () => {
    const first = messages().find((m) => m.seq > 0)?.seq
    if (!moreBefore || asking || root || !first) return
    asking = true
    try {
      const got = await call<MessagePage>('message::list', { conversation, before: first, limit: 50 })
      moreBefore = got.more_before
      setMessages((now) => merge(now, got.messages, []))
    } catch {
      // The person scrolls up again to ask again.
    } finally {
      asking = false
    }
  }

  const stop = hear((event) => {
    if (event.type === 'reload' && (event.conversation === conversation || event.conversation === '*')) void load()
    if (event.type === 'typing' && event.conversation === conversation && event.thread === root) {
      setTyping(event.person.display_name)
      clearTimeout(quiet)
      quiet = setTimeout(() => setTyping(null), 6000)
    }
    if (event.type !== 'messages' || event.conversation !== conversation) return
    const before = messages()
    const now = root
      ? merge(
          before,
          event.messages.filter((m) => m.id === root || m.thread === root),
          event.gone,
        )
      : withEvent({ messages: before, moreAfter: false }, event).messages
    if (now === before) return
    const came = now.filter((m) => m.seq > lastSeq(before))
    batch(() => {
      setMessages(now)
      if (came.some((m) => m.person.display_name === typing())) setTyping(null)
      // Who writes has read what was there; and what comes while they look is not new to them.
      if (came.some((m) => m.mine) || (iii.env.visible && lastSeq(before) <= newAfter())) setNewAfter(lastSeq(now))
    })
    if (came.length > 0) read()
  })
  onMount(() => void load())
  onCleanup(() => {
    stop()
    clearTimeout(quiet)
  })
  return { messages, loading, error, newAfter, typing, load, older }
}
