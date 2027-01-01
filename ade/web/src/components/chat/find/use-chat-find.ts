import {
  startTransition,
  useDeferredValue,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { ChatHit } from '@/lib/chat-requests'
import { findNeedle } from '@/lib/find-text'
import { findInSession } from '@/lib/sessions/api'
import {
  entryIdOfMessage,
  transcriptToMessages,
} from '@/lib/sessions/entry-mapper'
import type { Message } from '@/types/chat'
import {
  type FindPlace,
  firstPlace,
  indexOfPlace,
  nearestPlace,
  placeAt,
  rowOfPlace,
  spotsIn,
  totalOf,
  type WordsOf,
} from './spots'

/** What the message list marks and goes to. */
export interface FindMarks {
  needle: string
  /** The rows with hits. */
  rows: ReadonlySet<string>
  active: { messageId: string; occurrence: number } | null
  /** Another one with every search and step: the list goes to its hit once.
   *  Null: the hit came later, and the person may be reading. */
  visit: string | null
}

/** One search: what was typed, and where the person was. */
interface Search {
  needle: string
  number: number
  inView: readonly string[]
  /** The message to begin at, when the search came from outside, and what to
   *  look for when it doesn't show the text. */
  at?: { entryId: string; word?: string }
}

/** The part of the chat above what is loaded, as the server has it. */
interface Above {
  /** The entry this is above of. */
  anchor: string
  needle: string
  messages: Message[]
  state: 'reading' | 'read' | 'failed' | 'unknown'
}

export interface FindHistory {
  /** The chat's messages aren't here yet. */
  opening?: boolean
  hasMore: boolean
  oldestEntryId?: string
  loadingOlder?: boolean
}

const NO_MESSAGES: readonly Message[] = []

/** A pause in the typing before the server is asked. */
const ASK_AFTER_MS = 250

/**
 * Find in this chat. The loaded messages are searched here, at once; the
 * server is asked only which entries above them can hold the text. Both are
 * read as the page shows them, so the numbers are what is marked.
 */
export function useChatFind({
  sessionId,
  messages: allMessages,
  wordsOf,
  history,
  loadBackTo,
  inView,
}: {
  sessionId: string
  messages: readonly Message[]
  wordsOf: WordsOf
  history: FindHistory
  loadBackTo: ((entryId: string) => Promise<void>) | undefined
  /** The entries shown, from the top of the view down. */
  inView: () => readonly string[]
}) {
  const [open, setOpen] = useState(false)
  /** The first search since it was opened. */
  const [openedAt, setOpenedAt] = useState(0)
  const [focusRequest, setFocusRequest] = useState(0)
  const [query, setQueryText] = useState('')
  const [typed, setSearch] = useState<Search>({
    needle: '',
    number: 0,
    inView: [],
  })
  const [chosen, setChosen] = useState<
    (FindPlace & { search: number; step: number }) | null
  >(null)
  const [above, setAbove] = useState<Above | null>(null)
  /** The message older pages were loaded for, and whether they came. */
  const [askedFor, setAskedFor] = useState<string | null>(null)
  const [cameBack, setCameBack] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)
  // Behind the typing, and behind an answer that is being written. The needle
  // and where it was typed go together: a hit is gone to once.
  const search = useDeferredValue(typed)
  // Closed, it follows nothing: each new word would draw the chat view twice.
  const messages = useDeferredValue(open ? allMessages : NO_MESSAGES)
  // Opened again at once, the copy behind can still be the search before.
  const needle = open && search.number >= openedAt ? search.needle : ''

  const entries = useMemo(
    () =>
      open ? new Set(messages.map(({ id }) => entryIdOfMessage(id))) : null,
    [messages, open],
  )
  // Where the server's part begins. It stays there while older messages are
  // loaded; it moves when the chat was read again and that entry is gone.
  const oldestEntryId = history.hasMore ? history.oldestEntryId : undefined
  const [anchor, setAnchor] = useState<string | undefined>(undefined)
  if (
    entries &&
    oldestEntryId !== undefined &&
    anchor !== oldestEntryId &&
    !(anchor && entries.has(anchor))
  ) {
    setAnchor(oldestEntryId)
  }
  const latest = useRef(above)
  useLayoutEffect(() => {
    latest.current = above
  })
  const asks = needle !== '' && oldestEntryId !== undefined
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` asks again after a failure.
  useEffect(() => {
    if (!asks || !anchor) return
    // One more letter: the entries it can be in are among those known.
    const known = latest.current
    if (
      known?.anchor === anchor &&
      known.state === 'read' &&
      needle.includes(known.needle)
    )
      return
    let stopped = false
    let found: Message[] = []
    const say = (state: Above['state']) => {
      if (stopped) return
      // Behind the typing: a page can be a lot of text to read.
      startTransition(() =>
        setAbove({ anchor, needle, messages: found, state }),
      )
    }
    const ask = async () => {
      let before: string | undefined = anchor
      while (before && !stopped) {
        const page = await findInSession(sessionId, needle, before)
        if (!page) return say('unknown')
        found = [
          ...page.messages.flatMap((entry) =>
            transcriptToMessages([entry], sessionId),
          ),
          ...found,
        ]
        before = page.has_more ? page.oldest_entry_id : undefined
        say(before ? 'reading' : 'read')
      }
    }
    const timer = setTimeout(() => {
      ask().catch(() => say('failed'))
    }, ASK_AFTER_MS)
    return () => {
      stopped = true
      clearTimeout(timer)
    }
  }, [sessionId, needle, asks, anchor, attempt])

  const spots = useMemo(() => {
    if (!needle) return []
    const loaded = spotsIn(messages, wordsOf, needle, true)
    if (above?.anchor !== anchor || !above || !needle.includes(above.needle)) {
      return loaded
    }
    return [
      ...spotsIn(above.messages, wordsOf, needle, false).filter(
        (spot) => !entries?.has(spot.entryId),
      ),
      ...loaded,
    ]
  }, [messages, entries, wordsOf, needle, above, anchor])

  const answered =
    !asks ||
    (above?.anchor === anchor &&
      above?.state !== 'reading' &&
      (above?.needle === needle ||
        (above?.state === 'read' && needle.includes(above.needle))))
  const counting =
    typed !== search ||
    (needle !== '' && (!answered || history.opening === true))

  const mine = chosen?.search === search.number ? chosen : null
  const kept = mine && indexOfPlace(spots, mine) >= 0 ? mine : null
  // Asked for from outside: that message, loaded for it if it isn't here.
  const at = needle !== '' && !mine ? search.at : undefined
  const atSpot = at && spots.find((one) => one.entryId === at.entryId)
  const atMissing =
    at !== undefined &&
    oldestEntryId !== undefined &&
    loadBackTo !== undefined &&
    // Not while the copy behind is still without the messages.
    messages === allMessages &&
    !entries?.has(at.entryId) &&
    cameBack !== at.entryId
  // It may still come: no other hit is gone to first.
  const atComes =
    at !== undefined &&
    !atSpot &&
    (atMissing || counting || messages !== allMessages)
  // The words stand in two lines of it, say.
  const word = at?.word ? findNeedle(at.word) : ''
  const tryWord =
    at !== undefined &&
    entries?.has(at.entryId) &&
    !atSpot &&
    !atComes &&
    word !== '' &&
    word !== needle
  if (at?.word && tryWord) {
    setQueryText(at.word)
    setSearch({
      needle: word,
      number: search.number + 1,
      inView: search.inView,
      at: { entryId: at.entryId },
    })
  }
  const place =
    kept ??
    (mine
      ? nearestPlace(spots, messages, mine)
      : atSpot
        ? { entryId: atSpot.entryId, occurrence: 0 }
        : atComes || tryWord
          ? null
          : firstPlace(spots, messages, at ? [at.entryId] : search.inView))
  // The hit a search begins at stays the one, also when an answer that is
  // being written brings another that would have come first. One that is gone
  // gives way to its neighbour, and the list stays where it is.
  if (place && !kept) {
    setChosen({ ...place, search: search.number, step: mine?.step ?? 0 })
  }
  const spot = place && spots.find((one) => one.entryId === place.entryId)
  const row = spot?.loaded && place ? rowOfPlace(spot, place) : null
  const total = totalOf(spots)
  const index = place ? indexOfPlace(spots, place) : -1

  const failedSearch =
    asks &&
    above?.anchor === anchor &&
    above?.state === 'failed' &&
    above.needle === needle

  // A hit above what is loaded: the pages down from it first.
  const loadingOlder = history.loadingOlder === true
  const wanted =
    spot && !spot.loaded
      ? spot.entryId
      : atMissing && history.opening !== true
        ? (at?.entryId ?? null)
        : null
  useEffect(() => {
    if (!wanted || !loadBackTo || loadingOlder || askedFor === wanted) return
    setAskedFor(wanted)
    setCameBack(null)
    loadBackTo(wanted).finally(() => setCameBack(wanted))
  }, [wanted, loadingOlder, askedFor, loadBackTo])
  // The pages came, or didn't, and the hit isn't among them.
  const failedLoad =
    wanted !== null &&
    cameBack === wanted &&
    !loadingOlder &&
    messages === allMessages

  // Nothing found: a hit that comes with a later answer is only counted.
  const [emptySearch, setEmptySearch] = useState<number | null>(null)
  if (
    needle !== '' &&
    !counting &&
    !atComes &&
    !failedSearch &&
    messages === allMessages &&
    total === 0 &&
    emptySearch !== search.number
  ) {
    setEmptySearch(search.number)
  }
  const visit = kept?.step
    ? `${search.number}.${kept.step}`
    : emptySearch === search.number
      ? null
      : `${search.number}`
  const messageId = row?.messageId
  const occurrence = row?.occurrence
  const marks = useMemo<FindMarks | null>(
    () =>
      needle
        ? {
            needle,
            rows: new Set(
              spots.flatMap((one) =>
                one.loaded ? one.rows.map(({ messageId }) => messageId) : [],
              ),
            ),
            active:
              messageId !== undefined && occurrence !== undefined
                ? { messageId, occurrence }
                : null,
            visit,
          }
        : null,
    [needle, spots, messageId, occurrence, visit],
  )

  const start = (text: string, at?: Search['at']) =>
    setSearch(({ number }) => ({
      needle: findNeedle(text),
      number: number + 1,
      inView: inView(),
      at,
    }))
  const show = (text: string, at?: Search['at']) => {
    if (!open) setOpenedAt(typed.number + 1)
    setOpen(true)
    setFocusRequest((count) => count + 1)
    start(text, at)
  }
  return {
    open,
    query,
    marks,
    visit,
    focusRequest,
    index,
    total,
    /** Not every message has been looked at yet: the count can go up. */
    counting,
    failed: failedSearch
      ? ('search' as const)
      : failedLoad
        ? ('load' as const)
        : null,
    /** The server can't look above what is loaded. */
    loadedOnly: asks && above?.anchor === anchor && above?.state === 'unknown',
    show: () => show(query),
    /** Opens it at the first hit in one message, wherever that is. */
    showAt: ({ entryId, words, word }: ChatHit) => {
      setQueryText(words)
      setAskedFor(null)
      setCameBack(null)
      show(words, { entryId, word })
    },
    close: () => {
      setOpen(false)
      // Opened again, the search before must not go to its hit first.
      setSearch(({ number }) => ({ needle: '', number, inView: [] }))
      setChosen(null)
      setAbove(null)
      setAskedFor(null)
      setCameBack(null)
    },
    setQuery: (text: string) => {
      setQueryText(text)
      start(text)
    },
    step: (delta: 1 | -1) => {
      const from = index < 0 && delta < 0 ? 0 : index
      const next = placeAt(spots, (from + delta + total) % total)
      if (!next) return
      setAskedFor(null)
      setChosen({
        ...next,
        search: search.number,
        step: (kept?.step ?? 0) + 1,
      })
    },
    retry: () => {
      if (above?.state === 'failed') setAbove(null)
      setAskedFor(null)
      setAttempt((count) => count + 1)
    },
  }
}
