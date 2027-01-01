/**
 * The drafts of one page beside those of the browser's other windows. What a
 * page knows of a saved draft is only a copy: any other page may write it too.
 * So each one tells the others what it saved, and what it had heard by then:
 * whoever hears it takes it over, or joins it with what is not saved there.
 *
 * Words stay in a page's books until the session has them, and are tried again
 * until it does. Nobody else hears of them before, or they would have a copy
 * that knows nothing of what is typed next. Only a page that closes says
 * goodbye with the rest, for another one to save.
 */

import { flushSync } from 'react-dom'
import {
  type DraftAttachmentStore,
  draftFromMeta,
  reconcileDraftAttachments,
  saveDraftWithFiles,
} from '@/lib/attachments/draft-attachments'
import { isOffset } from '@/lib/attachments/placement'
import { refillComposers } from '@/lib/composer-refill'
import { errText, isFunctionNotFound } from '@/lib/errors'
import { publishLiveDraft } from '@/lib/live-drafts'
import { getSession } from '@/lib/sessions/api'
import type { Attachment, Conversation } from '@/types/chat'
import type { PendingDraft, SavedDraft } from '../use-conversations'
import { placesOf } from '../use-draft-catch-up'
import {
  type Draft,
  idsOf,
  joinDrafts,
  sameVersion,
  storedFiles,
  versionOf,
  type Written,
} from './draft-join'

/** What one page tells the others about the draft of chat `id`. */
export interface DraftNews extends Written {
  id: string
  /** Who tells it, and which of its news this is. */
  page: string
  n: number
  /** When that page joined the others: it has read everything saved before. */
  since: number
  /** The last it had heard of each other page when it began to save. */
  heard: Record<string, number>
  /** When the session had it. Without, it is a goodbye: somebody else has to save it. */
  savedAt?: number
}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null
const isVersion = (value: unknown) =>
  isObject(value) &&
  typeof value.text === 'string' &&
  (value.attachmentIds === undefined ||
    (Array.isArray(value.attachmentIds) &&
      value.attachmentIds.every((id) => typeof id === 'string')))
const isFile = (value: unknown) =>
  isObject(value) &&
  [value.id, value.name, value.type, value.attachmentId].every(
    (part) => typeof part === 'string',
  ) &&
  typeof value.size === 'number' &&
  (value.offset === undefined || isOffset(value.offset))

/** What comes in from another page, which may be another version of this one. */
export function isDraftNews(value: unknown): value is DraftNews {
  return (
    isVersion(value) &&
    isObject(value) &&
    typeof value.id === 'string' &&
    typeof value.page === 'string' &&
    [value.n, value.since, value.savedAt ?? 0].every(
      (part) => typeof part === 'number',
    ) &&
    isObject(value.heard) &&
    Array.isArray(value.files) &&
    value.files.every(isFile) &&
    isVersion(value.over) &&
    (value.maybe === undefined ||
      (Array.isArray(value.maybe) && value.maybe.every(isVersion)))
  )
}

export interface DraftSync {
  /**
   * Join the other pages: `tell` reaches them all. `read` hears of a chat
   * whose session could be read after all.
   */
  connectDrafts: (
    tell: (news: DraftNews) => void,
    read: (id: string) => void,
  ) => () => void
  heardDraft: (news: DraftNews) => void
  /**
   * Read the session's draft of `id` and join it with what is unsaved here.
   * Until that worked nothing of the chat is saved; rejects when it did not,
   * and tries again by itself.
   */
  readDraft: (id: string) => Promise<void>
  /** This page closes: tell what may not get saved any more. */
  leaveDrafts: () => void
}

/** The store's own state (`use-conversations`), by conversation id. */
export interface DraftBooks {
  /** Drafts live on a server; without one there is nothing to read. */
  shared: () => boolean
  conversation: (id: string) => Conversation | undefined
  patch: (id: string, patch: (c: Conversation) => Conversation) => void
  texts: Map<string, string>
  attachments: DraftAttachmentStore
  /** The session's draft, as last saved, heard of or read here. */
  lastSaved: Map<string, SavedDraft>
  /** Saves that were sent and not confirmed: the session may hold any. */
  sent: Map<string, SavedDraft[]>
  /** The last save, where it failed. */
  failed: Map<string, PendingDraft>
  /** Where the files stood in each draft when it was last read or shown: the
   *  chips a composer reports don't tell. */
  places: Map<string, string>
  /** The draft here is only what the session holds, nothing written here. */
  onlyRead: (id: string) => void
  /** Words of a window that closed are this one's to keep. */
  tookWords: (id: string) => void
  /** Drop the save that waits for the person to stop typing. */
  cancel: (id: string) => void
  /** Save what the store has for `id`, as if it had just been written. */
  save: (id: string) => void
}

/** Unconfirmed saves remembered per chat, while the server is away for long. */
const MAX_SENT = 10
/** How long after a failure it is tried again; the last one from then on. */
const RETRY_MS = [2_000, 5_000, 15_000, 60_000]

const newPageId = () =>
  `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`

export function createDraftSync(books: DraftBooks) {
  const { texts, attachments, lastSaved, sent, failed, places } = books
  const page = newPageId()
  let n = 0
  let since = Date.now()
  let tell: ((news: DraftNews) => void) | null = null
  const heardOf = new Map<string, number>()
  /** What this page saved last in a chat, until somebody else did. */
  const mine = new Map<string, DraftNews>()
  let tellRead: (id: string) => void = () => {}
  /**
   * The chats a person changed something in, until that is saved. Only these
   * are ever saved: what was read, the bytes of a file included, is not.
   */
  const changed = new Set<string>()
  /** Being read, or never read: nothing of these is saved. */
  const unread = new Set<string>()
  /** The last save got no answer: it may have landed, and more since. */
  const doubt = new Set<string>()
  const retries = new Map<
    string,
    { timer?: ReturnType<typeof setTimeout>; times: number }
  >()
  /** News heard per chat: a read that began before them is out of date. */
  const turns = new Map<string, number>()
  const nextTurn = (id: string) => void turns.set(id, (turns.get(id) ?? 0) + 1)
  /** Saves from here that ended, likewise: `read` could answer with an older
      draft of our own. */
  const ended = new Map<string, number>()
  const saveEnded = (id: string) => void ended.set(id, (ended.get(id) ?? 0) + 1)
  const turnOf = (id: string) => `${turns.get(id)} ${ended.get(id)}`

  const draftOf = (id: string) => {
    const conv = books.conversation(id)
    const own = attachments.get(id)
    // Files alone go with the words they were read with, not with those of a
    // list read since.
    const words = texts.get(id) ?? (own && lastSaved.get(id)?.text)
    return {
      text: words ?? conv?.draftText ?? '',
      chips: own ?? conv?.draftAttachments ?? [],
    }
  }
  const wordsOf = (id: string): Draft => {
    const { text, chips } = draftOf(id)
    return { text, files: storedFiles(chips) }
  }
  const knownOf = (id: string): SavedDraft => {
    const conv = books.conversation(id)
    const ids = idsOf(storedFiles(conv?.draftAttachments ?? []))
    const saved = lastSaved.get(id)
    return saved
      ? { text: saved.text, attachmentIds: saved.attachmentIds ?? ids }
      : { text: conv?.draftText ?? '', attachmentIds: ids }
  }

  /** Written here and not known to be with the session. */
  const isUnsaved = (id: string) =>
    changed.has(id) &&
    !books.conversation(id)?.draft &&
    (sent.has(id) || !sameVersion(versionOf(wordsOf(id)), knownOf(id)))

  const written = (id: string): Written => ({
    ...wordsOf(id),
    over: knownOf(id),
    maybe: sent.get(id) ?? [],
  })

  /**
   * Read or save `id` once more, whichever it lacks. A save without an answer
   * looks first: another device may have gone on from it.
   */
  const goOn = (id: string) => {
    if (!books.shared()) return
    if (unread.has(id) || (doubt.has(id) && isUnsaved(id)))
      void readDraft(id).catch(() => {})
    else if (isUnsaved(id)) books.save(id)
  }
  const retry = (id: string) => {
    const { timer: waiting, times } = retries.get(id) ?? { times: 0 }
    // One that failed meanwhile does not put it off.
    if (waiting !== undefined) return
    const pause = RETRY_MS[Math.min(times, RETRY_MS.length - 1)]
    const timer = setTimeout(() => {
      retries.set(id, { times: times + 1 })
      goOn(id)
    }, pause)
    retries.set(id, { timer, times })
  }
  const settled = (id: string) => {
    clearTimeout(retries.get(id)?.timer)
    retries.delete(id)
  }

  const announce = (
    id: string,
    what: Written & Pick<DraftNews, 'savedAt'>,
    heard = Object.fromEntries(heardOf),
  ): DraftNews => {
    n += 1
    const news: DraftNews = { ...what, id, page, n, since, heard }
    tell?.(news)
    return news
  }

  /**
   * Save a draft and keep the books on it. While the call runs, and for good
   * when it fails, the session may hold either version: a call that timed out
   * can still land. Resolves to the files the session refused.
   */
  const saveDraft = async (
    id: string,
    draft: SavedDraft,
  ): Promise<string[] | undefined> => {
    const entry = lastSaved.get(id)
    const over = knownOf(id)
    const { text } = draft
    // A list of files whose own save failed still has to get there.
    const attachmentIds = draft.attachmentIds ?? failed.get(id)?.attachmentIds
    // A text-only save leaves the session's list as it was.
    const next = { text, attachmentIds: attachmentIds ?? over.attachmentIds }
    const others = sent.get(id) ?? []
    const heard = Object.fromEntries(heardOf)
    const files = [
      ...storedFiles(draftOf(id).chips),
      ...storedFiles(books.conversation(id)?.draftAttachments ?? []),
    ]
    sent.set(id, [...others, next].slice(-MAX_SENT))
    try {
      const { refused } = await saveDraftWithFiles(id, text, attachmentIds)
      saveEnded(id)
      const got = refused === undefined ? next : { ...over, text }
      failed.delete(id)
      doubt.delete(id)
      settled(id)
      if (lastSaved.get(id) === entry) {
        lastSaved.set(id, got)
        sent.delete(id)
      }
      // Another page saved meanwhile: nobody knows which came last.
      else sent.set(id, [got])
      if (!isUnsaved(id)) changed.delete(id)
      const what = {
        text,
        files: (got.attachmentIds ?? []).flatMap(
          (one) => files.find((file) => file.attachmentId === one) ?? [],
        ),
        over,
        savedAt: Date.now(),
      }
      mine.set(id, announce(id, what, heard))
      return refused
    } catch (error) {
      saveEnded(id)
      if (errText(error).includes('session/not_found')) {
        // A deleted chat has no draft to save.
        failed.delete(id)
        sent.delete(id)
        lastSaved.set(id, next)
        settled(id)
      } else {
        failed.set(id, { id, text, attachmentIds })
        const answered =
          errText(error).includes('session/') || isFunctionNotFound(error)
        if (answered) doubt.delete(id)
        else doubt.add(id)
        retry(id)
      }
      throw error
    }
  }

  /** Show `next` as the draft of `id`; files only this page has stay. */
  const put = (id: string, next: Draft) => {
    const { text, chips } = draftOf(id)
    const had = { text, files: storedFiles(chips) }
    const spots = placesOf(next.files)
    const moved = spots !== '' && spots !== places.get(id)
    if (moved) places.set(id, spots)
    if (!moved && sameVersion(versionOf(next), versionOf(had))) {
      // A composer may still show what a list read since has replaced.
      publishLiveDraft(id, next.text)
      flushSync(() => refillComposers(id, next.text))
      return
    }
    const shown: Attachment[] = [
      ...(reconcileDraftAttachments(chips, next.files) ?? []),
      ...chips.filter((chip) => !chip.attachmentId),
    ]
    texts.set(id, next.text)
    attachments.delete(id)
    attachments.set(id, shown)
    books.patch(id, (c) => ({
      ...c,
      draftText: next.text || undefined,
      draftAttachments: shown.length > 0 ? shown : undefined,
    }))
    publishLiveDraft(id, next.text)
    flushSync(() => refillComposers(id))
  }

  /** `there` is what the session holds now; what is unsaved here is joined. */
  const takeOver = (id: string, there: Draft, first = false) => {
    const isOther = !sameVersion(versionOf(there), versionOf(wordsOf(id)))
    const next = isUnsaved(id) ? joinDrafts(there, written(id), first) : there
    // As shown: before what is known changes, which an untouched draft shows.
    put(id, next)
    lastSaved.set(id, versionOf(there))
    mine.delete(id)
    if (isUnsaved(id)) {
      texts.set(id, next.text)
      return
    }
    changed.delete(id)
    failed.delete(id)
    if (isOther) books.onlyRead(id)
    books.cancel(id)
  }

  const heardDraft = (news: DraftNews) => {
    const { id } = news
    heardOf.set(news.page, news.n)
    nextTurn(id)
    // Both sides put the same one ahead, and end up with the same words.
    const first = page < news.page
    if (news.savedAt === undefined) {
      if (!books.conversation(id) && !lastSaved.has(id))
        lastSaved.set(id, news.over)
      const own = isUnsaved(id) ? written(id) : null
      const known = knownOf(id)
      const there = {
        text: known.text,
        files: [...wordsOf(id).files, ...news.files].filter(
          ({ attachmentId }, i, all) =>
            known.attachmentIds?.includes(attachmentId) &&
            all.findIndex((f) => f.attachmentId === attachmentId) === i,
        ),
      }
      const theirs = joinDrafts(there, news)
      lastSaved.set(id, known)
      put(id, own ? joinDrafts(theirs, own, first) : theirs)
      // A save of theirs may still land.
      const maybe = [...(sent.get(id) ?? []), ...(news.maybe ?? [])]
      if (maybe.length > 0) sent.set(id, maybe.slice(-MAX_SENT))
      changed.add(id)
      books.tookWords(id)
      if (!isUnsaved(id)) changed.delete(id)
      goOn(id)
      return
    }
    const last = mine.get(id)
    // It was saved without knowing of the one saved here. Which of the two
    // the session kept nobody can say.
    const crossed =
      last !== undefined &&
      (news.heard[page] ?? 0) < last.n &&
      (last.savedAt ?? 0) >= news.since &&
      !sameVersion(versionOf(last), versionOf(news))
    if (crossed) {
      if (!isUnsaved(id)) {
        put(id, first ? joinDrafts(last, news) : joinDrafts(news, last))
        lastSaved.set(id, versionOf(news))
        mine.delete(id)
      } else takeOver(id, news, first)
      sent.set(id, [...(sent.get(id) ?? []), versionOf(last)].slice(-MAX_SENT))
      changed.add(id)
    } else takeOver(id, news, first)
    // This is what the session holds: it need not be read any more.
    wasRead(id)
  }

  const wasRead = (id: string) => {
    doubt.delete(id)
    // One that is still to be saved keeps its pauses: that may fail again.
    if (!isUnsaved(id)) settled(id)
    if (unread.delete(id)) tellRead(id)
    goOn(id)
  }

  const reading = new Map<string, Promise<void>>()
  const read = async (id: string): Promise<void> => {
    unread.add(id)
    const now = () => turnOf(id)
    for (;;) {
      const turn = now()
      try {
        if (!books.shared()) throw new Error('The sessions are away.')
        // One lost answer is no reason to give up: asked twice.
        const meta = await getSession(id).catch(() => getSession(id))
        if (now() === turn && meta) {
          const draft = draftFromMeta(meta)
          takeOver(id, {
            text: draft.draftText ?? '',
            files: storedFiles(draft.draftAttachments ?? []),
          })
        }
        if (now() === turn) break
      } catch (error) {
        // Unless somebody told meanwhile what it holds.
        if (!unread.has(id)) return
        retry(id)
        throw error
      }
      if (!unread.has(id)) return
    }
    wasRead(id)
  }
  const readDraft = (id: string): Promise<void> => {
    const under = reading.get(id)
    if (under) return under
    nextTurn(id)
    const run = read(id).finally(() => reading.delete(id))
    reading.set(id, run)
    return run
  }

  /** The chats with something unsaved. */
  const unsavedChats = () => [...changed].filter(isUnsaved)

  return {
    /** A background session read must not overtake a window handoff or news. */
    revision: (id: string) => turns.get(id) ?? 0,
    /** What was read under an older one is out of date, also because of a save
     *  from here. */
    turnOf,
    caughtUp: (id: string, more: boolean) => {
      nextTurn(id)
      // The session was read after our last news: those words are no longer
      // a competing save when the next window speaks.
      mine.delete(id)
      if (!more) {
        changed.delete(id)
        sent.delete(id)
        failed.delete(id)
        settled(id)
      }
    },
    saveDraft,
    unsavedChats,
    isUnread: (id: string) => unread.has(id),
    /** A person wrote in `id`, or changed its files. */
    draftChanged: (id: string) => void changed.add(id),
    /** Before a save that counts: rejects when the session can't be read. */
    lookFirst: async (id: string) => {
      if (unread.has(id) || doubt.has(id)) await readDraft(id)
    },
    /** The chat is deleted. */
    forgetDraft: (id: string) => {
      for (const book of [
        texts,
        attachments,
        lastSaved,
        sent,
        failed,
        mine,
        places,
      ])
        book.delete(id)
      for (const marks of [changed, unread, doubt]) marks.delete(id)
      settled(id)
      books.cancel(id)
    },
    /** Everything that waits is tried now: the sessions are back, or the page may go. */
    retryDrafts: () => {
      for (const id of new Set([...unread, ...unsavedChats()])) goOn(id)
    },
    stopRetries: () => {
      for (const id of [...retries.keys()]) settled(id)
    },
    heardDraft,
    readDraft,
    connectDrafts: (
      to: (news: DraftNews) => void,
      read: (id: string) => void,
    ) => {
      since = Date.now()
      tell = to
      tellRead = read
      return () => {
        if (tell !== to) return
        tell = null
        tellRead = () => {}
      }
    },
    leaveDrafts: () => {
      for (const id of unsavedChats()) announce(id, written(id))
    },
  }
}
