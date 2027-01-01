import { type Accessor, batch, createSignal, iii, onCleanup, onMount } from '@iii-dev/native-ui'
import { merge, withEvent } from '../../ui/src/order'
import type { Message, MessagePage } from './api'
import { call, hear, say } from './api'

/**
 * What part of the talk the list holds. The app opens a list at its first row or at its last one, and nothing scrolls
 * it but the person. So one that is opened at a message begins a little before it and goes on `after` it, or, for what
 * was said before, ends there.
 */
type Part = 'latest' | 'after' | 'before'

export interface Talk {
  messages: Accessor<readonly Message[]>
  loading: Accessor<boolean>
  error: Accessor<string | null>
  /** Where what is new to the person begins: the `seq` of the last one they had read. */
  newAfter: Accessor<number>
  typing: Accessor<string | null>
  part: Accessor<Part>
  /** Somebody wrote below what the person sees, or the list ends before the last one. */
  behind: Accessor<boolean>
  /** Something was said before the first one of a list that goes on after a message. */
  hasEarlier: Accessor<boolean>
  /** The message it was opened at, to tell it from the others. */
  found: Accessor<string | null>
  /** Another number each time it ends somewhere else: the list is made anew, for it opens at its end. */
  place: Accessor<number>
  load: () => Promise<void>
  older: () => Promise<void>
  /** Opens it at this message. Null: at the last one. */
  show: (message: string | null, part?: Part) => Promise<void>
  /** The end of the list came into view. */
  ended: () => void
  /** The person sent this message from here: they want to see it. */
  wrote: (id: string) => void
}

const lastOf = (messages: readonly Message[]) => messages[messages.length - 1]?.id
const lastSeq = (messages: readonly Message[]) => messages.reduce((most, m) => Math.max(most, m.seq), 0)

/** So many lines can stand under a message, and it is still on a small screen. */
const ROOM = 16
/** About how many a message takes, for the app is not told: with who wrote it, and a file or a card. */
const linesOf = (m: Message) =>
  m.text.split('\n').reduce((sum, line) => sum + 1 + Math.floor(line.length / 40), 1) +
  (m.files.length + m.previews.length > 0 || m.forward ? 6 : 0) +
  (m.ask ? 8 : 0) +
  m.things.length * 5

/** So many stand over the one it is opened at, to know what it answers. */
const OVER = 2
/** A list that is at its end and gets a row says within this time that its end is in view. */
const FOLLOWS = 500

/** Where the one it is opened at stands in what was read, or -1: when the few after it fit under it, or it is not there. */
function placeOf(messages: readonly Message[], message: string | null): number {
  const at = message ? messages.findIndex((m) => m.id === message) : -1
  return messages.slice(at + 1).reduce((sum, m) => sum + linesOf(m), 0) <= ROOM ? -1 : at
}

/** The messages of a conversation, or of one thread in it, kept up to date while the page lives. */
export function useTalk(conversation: string, root: string | null, seen: number, begin: string | null = null): Talk {
  const [messages, setMessages] = createSignal<readonly Message[]>([])
  const [loading, setLoading] = createSignal(true)
  const [error, setError] = createSignal<string | null>(null)
  const [newAfter, setNewAfter] = createSignal(seen)
  const [typing, setTyping] = createSignal<string | null>(null)
  const [part, setPart] = createSignal<Part>(begin ? 'after' : 'latest')
  const [hasEarlier, setHasEarlier] = createSignal(false)
  const [place, setPlace] = createSignal(1)
  const [found, setFound] = createSignal(begin)
  /** They scrolled up, and somebody wrote below. */
  const [below, setBelow] = createSignal(false)
  const behind = () => below() || part() !== 'latest'
  /** The message it is to be opened at, and how. */
  let at: { message: string; part: Part } | null = begin ? { message: begin, part: 'after' } : null
  let moreBefore = false
  let moreAfter = false
  let asking = false
  /** The next page that is read makes the list anew. */
  let isAnew = false
  /** Runs from a new last row until the end of the list is in view. */
  let follows: ReturnType<typeof setTimeout> | undefined
  /** What they wrote here, until they see it. */
  let own: string | null = null
  /** The last one they had read. */
  let readTo = 0
  let quiet: ReturnType<typeof setTimeout> | undefined

  const read = () => {
    // The mark goes to the last one that is shown: later ones may be read already.
    if (!iii.env.visible || behind() || follows) return
    const last = lastSeq(messages())
    if (last === 0) return
    readTo = last
    void (
      root ? call('thread::read', { message: root }) : call('conversation::read', { conversation, seq: last })
    ).catch(() => {})
  }

  /** The last row is another one: is the person there to see it? */
  const grew = () => {
    clearTimeout(follows)
    follows = setTimeout(() => {
      follows = undefined
      if (own && isHere(own)) void show(null)
      else
        batch(() => {
          setBelow(true)
          if (readTo) setNewAfter(readTo)
        })
    }, FOLLOWS)
  }
  const isHere = (id: string) => messages().some((m) => m.id === id)
  const isThere = () => {
    clearTimeout(follows)
    follows = undefined
    if (own && isHere(own)) own = null
    setBelow(false)
  }

  const put = (all: readonly Message[], hasBefore: boolean, hasAfter: boolean) => {
    const last = lastOf(messages())
    const stands = placeOf(all, at?.message ?? null)
    if (stands < 0) at = null
    const next = at?.part ?? 'latest'
    const from = next === 'after' ? Math.max(0, stands - OVER) : 0
    moreBefore = hasBefore
    moreAfter = hasAfter
    batch(() => {
      if (isAnew || next !== part()) {
        // Who opened it is at its end, or at its first row.
        isThere()
        setPlace((n) => n + 1)
      } else if (next === 'latest' && last && last !== lastOf(all)) grew()
      setPart(next)
      setHasEarlier(hasBefore || from > 0)
      setMessages(next === 'before' ? all.slice(0, stands + 1) : all.slice(from))
    })
    isAnew = false
  }

  const load = async () => {
    try {
      if (root) {
        const got = await call<{ message: Message | null; replies: Message[]; seen: number }>('thread::get', {
          message: root,
        })
        // Where the line stands is decided once: it does not move while the person looks.
        if (newAfter() === 0) setNewAfter(got.seen ?? 0)
        put(got.message ? [got.message, ...got.replies] : [], false, false)
      } else {
        const asked = at
        const got = await call<MessagePage>('message::list', {
          conversation,
          limit: asked ? 100 : 50,
          ...(asked ? { around: asked.message } : {}),
        })
        // The person went elsewhere meanwhile.
        if (asked !== at) return
        put(got.messages, got.more_before, got.more_after)
      }
      setError(null)
      read()
    } catch (e) {
      // What was read before stays.
      if (messages().length === 0) setError(say(e))
      else if (isAnew) iii.ui.toast(say(e), 'error')
      isAnew = false
    } finally {
      setLoading(false)
    }
  }

  /** What was missed while nothing was heard. Who reads on after a message stays where they are. */
  const again = async () => {
    const first = messages().find((m) => m.seq > 0)?.seq
    if (part() !== 'after' || root || !first) return load()
    const known = lastSeq(messages())
    try {
      const got = await call<MessagePage>('message::list', { conversation, after: first - 1, limit: 200 })
      if (part() !== 'after') return
      if (lastSeq(got.messages) >= known) moreAfter = got.more_after
      setMessages((now) => merge(now, got.messages, []))
    } catch {
      // What was read before stays.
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

  /** The next ones of a list that goes on after a message; at the last one it is a list like any other. */
  const later = async () => {
    if (asking) return
    asking = true
    try {
      if (moreAfter) {
        const got = await call<MessagePage>('message::list', { conversation, after: lastSeq(messages()), limit: 50 })
        moreAfter = got.more_after
        setMessages((now) => merge(now, got.messages, []))
      } else {
        at = null
        isAnew = true
        await load()
      }
    } catch {
      // The person scrolls there again to ask again.
    } finally {
      asking = false
    }
  }

  const ended = () => {
    if (part() === 'after') void later()
    if (part() !== 'latest') return
    const isNew = !!follows || below()
    isThere()
    if (isNew) read()
  }

  const show = async (message: string | null, as: Part = 'after') => {
    at = message ? { message, part: as } : null
    own = null
    setFound(message)
    if (!message && part() === 'latest') {
      // All of it is here: only the list is to open at its end again.
      isThere()
      setPlace((n) => n + 1)
      read()
      return
    }
    isAnew = true
    await load()
  }

  const wrote = (id: string) => {
    if (part() !== 'latest' || (below() && isHere(id))) void show(null)
    // It may come yet, or be the last row since a moment.
    else if (follows || !isHere(id)) own = id
  }

  const stop = hear((event) => {
    if (event.type === 'reload' && (event.conversation === conversation || event.conversation === '*')) void again()
    if (event.type === 'typing' && event.conversation === conversation && event.thread === root) {
      setTyping(event.person.display_name)
      clearTimeout(quiet)
      quiet = setTimeout(() => setTyping(null), 6000)
    }
    if (event.type !== 'messages' || event.conversation !== conversation) return
    const before = messages()
    const here = new Set(before.map((m) => m.id))
    // It has no number before it is sent, and only what is written here comes without one.
    const waits = event.messages.find(
      (m) => m.seq === 0 && !here.has(m.id) && (root ? m.thread === root : !m.thread || m.also),
    )
    if (waits) wrote(waits.id)
    if (waits && part() !== 'latest') return
    const isCut = part() === 'before' || (part() === 'after' && moreAfter)
    const now = root
      ? merge(
          before,
          event.messages.filter(
            (m) => here.has(m.id) || (!isCut && m.thread === root && (m.seq === 0 || m.seq > lastSeq(before))),
          ),
          event.gone,
        )
      : withEvent({ messages: before, moreAfter: isCut }, event).messages
    if (now === before) return
    const came = now.filter((m) => m.seq > lastSeq(before))
    batch(() => {
      setMessages(now)
      if (came.some((m) => m.person.display_name === typing())) setTyping(null)
      // Who writes has read what was there; and what comes while they look is not new to them.
      if (came.some((m) => m.mine) || (iii.env.visible && lastSeq(before) <= newAfter())) setNewAfter(lastSeq(now))
      if (part() !== 'latest' || lastOf(now) === lastOf(before)) return
      if (below() && own && isHere(own)) void show(null)
      else grew()
    })
    if (came.length > 0) read()
  })
  onMount(() => void load())
  onCleanup(() => {
    stop()
    clearTimeout(quiet)
    clearTimeout(follows)
  })
  return {
    messages,
    loading,
    error,
    newAfter,
    typing,
    part,
    behind,
    hasEarlier,
    found,
    place,
    load,
    older,
    show,
    ended,
    wrote,
  }
}
