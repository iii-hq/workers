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
  /** It ends at the message it was opened at: there are later ones. */
  behind: Accessor<boolean>
  /** The message it was opened at, to tell it from the others. */
  found: Accessor<string | null>
  /** Another number each time it ends somewhere else: the list is made anew, for it opens at its end. */
  place: Accessor<number>
  load: () => Promise<void>
  older: () => Promise<void>
  /** Ends at this message. Null: at the last one. */
  show: (message: string | null) => Promise<void>
}

const lastSeq = (messages: readonly Message[]) => messages.reduce((most, m) => Math.max(most, m.seq), 0)

/** So many lines can stand under a message, and it is still on a small screen. */
const ROOM = 16
/** About how many a message takes, for the app is not told: with who wrote it, and a file or a card. */
const linesOf = (m: Message) =>
  m.text.split('\n').reduce((sum, line) => sum + 1 + Math.floor(line.length / 40), 1) +
  (m.files.length + m.previews.length > 0 || m.forward ? 6 : 0)

/**
 * Those up to the one that was asked for, and whether some are left out: the app opens a list at its end. The few that
 * fit under it are left out neither.
 */
function upTo(messages: readonly Message[], message: string | null): [readonly Message[], boolean] {
  const at = message ? messages.findIndex((m) => m.id === message) : -1
  const after = messages.slice(at + 1)
  if (at < 0 || after.reduce((sum, m) => sum + linesOf(m), 0) <= ROOM) return [messages, false]
  return [messages.slice(0, at + 1), true]
}

/** The messages of a conversation, or of one thread in it, kept up to date while the page lives. */
export function useTalk(conversation: string, root: string | null, seen: number, begin: string | null = null): Talk {
  const [messages, setMessages] = createSignal<readonly Message[]>([])
  const [loading, setLoading] = createSignal(true)
  const [error, setError] = createSignal<string | null>(null)
  const [newAfter, setNewAfter] = createSignal(seen)
  const [typing, setTyping] = createSignal<string | null>(null)
  const [behind, setBehind] = createSignal(false)
  const [place, setPlace] = createSignal(1)
  const [found, setFound] = createSignal(begin)
  /** The message it ends at. */
  let end = begin
  let moreBefore = false
  let asking = false
  let quiet: ReturnType<typeof setTimeout> | undefined

  const read = () => {
    // The mark goes to the last one that is shown: later ones may be read already.
    if (!iii.env.visible || behind()) return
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
        const [shown, more] = upTo(got.message ? [got.message, ...got.replies] : [], end)
        batch(() => {
          setMessages(shown)
          setBehind(more)
        })
      } else {
        const asked = end
        const got = await call<MessagePage>('message::list', {
          conversation,
          limit: asked ? 100 : 50,
          ...(asked ? { around: asked } : {}),
        })
        // The person went elsewhere meanwhile.
        if (asked !== end) return
        const [shown, more] = upTo(got.messages, asked)
        moreBefore = got.more_before
        batch(() => {
          setMessages(shown)
          setBehind(more || (!!asked && got.more_after))
        })
      }
      if (!behind()) end = null
      setError(null)
      read()
    } catch (e) {
      // What was read before stays.
      if (messages().length === 0) setError(say(e))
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

  const show = async (message: string | null) => {
    end = message
    setFound(message)
    await load()
    setPlace((n) => n + 1)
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
    const here = new Set(before.map((m) => m.id))
    // Who writes wants to see it there. It has no number before it is sent.
    const written = event.messages.some(
      (m) => m.seq === 0 && !here.has(m.id) && (root ? m.thread === root : !m.thread || m.also),
    )
    if (behind() && written) {
      void show(null)
      return
    }
    const now = root
      ? merge(
          before,
          event.messages.filter((m) => (behind() ? here.has(m.id) : m.id === root || m.thread === root)),
          event.gone,
        )
      : withEvent({ messages: before, moreAfter: behind() }, event).messages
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
  return { messages, loading, error, newAfter, typing, behind, found, place, load, older, show }
}
