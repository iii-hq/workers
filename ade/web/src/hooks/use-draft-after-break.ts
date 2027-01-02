import { useCallback, useEffect, useMemo, useRef } from 'react'
import { flushSync } from 'react-dom'
import {
  draftAttachmentIds,
  draftFromMeta,
  hasUnstoredDraftAttachments,
  placesOf,
  reconcileDraftAttachments,
  withoutPlace,
} from '@/lib/attachments/draft-attachments'
import { lastQueued } from '@/lib/backend/harness-send'
import {
  asksIfSent,
  type DraftContent,
  draftAfterBreak,
  isDraftSent,
  isEmptyDraft,
  isSameDraft,
  joinTexts,
  type KeptDraft,
} from '@/lib/draft-after-break'
import { draftReplaced, setDraftUnclear } from '@/lib/draft-replaced'
import { readQueued } from '@/lib/queued-messages'
import { holdReload, RELOAD_HELD_AT_MOST_MS } from '@/lib/reload-hold'
import { getSession } from '@/lib/sessions/api'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'
import type { Attachment, Message } from '@/types/chat'

/** A read that takes longer is tried again. */
const READ_MS = 10_000
const RETRY_MOST_MS = 30_000
/** How long a save from before the break may still take. */
const OLD_SAVE_MS = 3_000
/** The newest messages; further back only when none of them is known. */
const TAIL_LIMITS = [15, 200]
/** After so many failures nobody knows whether a draft was sent: it stays. */
const READ_TRIES = 3
/** A message that was just sent is in neither place for a moment: the harness
 *  reads the agent and the folder's rules before it writes it down. */
const LOOK_AGAIN_MS = 2_000
/** How often a session is read again whose draft changes meanwhile. */
const ROUNDS_MOST = 3
const SAVE_TRIES = 3

/** A chat's draft, as this tab holds it. */
export interface HeldDraft {
  text: string
  attachments: Attachment[]
}

interface Break {
  /** The entries the chat had when the connection went. A closed one hears of
   *  no new ones, so some that it doesn't know can be older, too. */
  known: ReadonlySet<string>
  /** The messages that waited for the agent already: none of them is this
   *  draft, whatever it says. */
  waited: ReadonlySet<string>
  /** What its composer showed then: reading the list again changes the chat's
   *  own copy, not the composer. */
  shown: HeldDraft
  confirmed: DraftContent
  /** A save was on its way whose answer may still come. */
  isSaving: boolean
  /** The settling that counts: a second break begins another. */
  run?: symbol
}

const contentOf = ({ text, attachments }: HeldDraft): DraftContent => ({
  text,
  files: draftAttachmentIds(attachments),
})

/** Whether the files stand at the same places in the words. */
const standAlike = (a: HeldDraft, b: HeldDraft) => {
  const places = placesOf(b.attachments)
  return a.attachments.every(({ id, offset }) => offset === places.get(id))
}

const wait = (ms: number) => new Promise<void>((done) => setTimeout(done, ms))

/**
 * Drafts over a break in the connection. While it is gone nothing is saved:
 * the SDK would keep the save and send it on return, over whatever another
 * device did meanwhile. Once it is back each chat's draft is compared with
 * the session's (`draftAfterBreak`), and until then its saves wait.
 */
export function useDraftAfterBreak(drafts: {
  /** `undefined` while the server keeps no drafts. */
  connected: boolean | undefined
  /** Changes when it came back, also within one render. */
  returns: number
  /** The chats whose composer is on screen. */
  open: () => Iterable<string>
  /** The chats with something in this tab that was typed or attached here. */
  touched: () => Iterable<string>
  /** What its composer shows. `undefined` for a chat without a session. */
  held: (id: string) => HeldDraft | undefined
  /** The parts of it that were typed or attached here. */
  written: (id: string) => Partial<HeldDraft>
  entries: (id: string) => Iterable<string>
  confirmed: (id: string) => DraftContent
  attempts: (id: string) => readonly DraftContent[]
  /** Whether it stayed after an earlier break, and how it came here. */
  kept: (id: string) => KeptDraft | undefined
  /** Resolves when no save or upload of the chat is on its way. */
  idle: (id: string) => Promise<unknown>
  /** The chat's newest messages. */
  newest: (
    id: string,
    options: { limit: number; timeoutMs: number },
  ) => Promise<{ items: TranscriptItem[]; hasMore: boolean }>
  /** The chat's draft is `draft` now, and the session holds `confirmed`. */
  settle: (
    id: string,
    draft: HeldDraft,
    confirmed: DraftContent,
    how: {
      words: string
      /** Something in it is only here. */
      isOwn: boolean
      /** The session has none any more, and nobody sent it. */
      isKept: boolean
      /** The composer shows another one, and has to start over. */
      showsAnother: boolean
    },
  ) => void
  /** Save the chat's draft; resolves once it was tried. */
  save: (id: string) => Promise<unknown>
}): {
  /** The connection has just broken off. */
  lost: () => void
  /** Whether the chat's saves wait. */
  holds: (id: string) => boolean
  /** Resolves once they don't: it is clear what the chat's draft is. */
  settled: (id: string) => Promise<void>
  /** The chat's composer comes on screen. */
  opened: (id: string) => void
  /** What the chat's composer showed when the connection went, until it is
   *  clear what became of its draft. */
  shown: (id: string) => HeldDraft | undefined
  /** The list of chats was read again, and their drafts with it. */
  listed: () => void
} {
  const latest = useRef(drafts)
  latest.current = drafts
  const breaks = useRef(new Map<string, Break>())
  /** What each composer on screen was filled with. Until somebody writes in it
   *  that is what it shows, whatever the list of chats says by now. */
  const filled = useRef(new Map<string, HeldDraft>())
  const wasConnected = useRef(false)
  const offline = useRef(false)
  /** The list of chats is from before the break. */
  const isListOld = useRef(false)

  const waiting = useRef(new Map<string, (() => void)[]>())
  const forget = useCallback((id: string) => {
    breaks.current.delete(id)
    setDraftUnclear(id, false)
    const resolvers = waiting.current.get(id) ?? []
    waiting.current.delete(id)
    for (const resolve of resolvers) resolve()
  }, [])
  useEffect(
    () => () => {
      for (const id of [...breaks.current.keys()]) forget(id)
    },
    [forget],
  )

  const note = useCallback((id: string, how: 'open' | 'opening' | 'closed') => {
    if (breaks.current.has(id)) {
      setDraftUnclear(id, true)
      return
    }
    const { held, written, attempts, entries } = latest.current
    const isUntouched = Object.keys(written(id)).length === 0
    const box =
      how === 'open' && isUntouched ? filled.current.get(id) : undefined
    const shown = box ?? held(id)
    if (!shown) return
    const confirmed = box ? contentOf(box) : latest.current.confirmed(id)
    const isBlank = [contentOf(shown), confirmed, ...attempts(id)].every(
      isEmptyDraft,
    )
    // Nothing of a closed chat could be wrong or lost: the list brings it.
    if (how === 'closed' && isBlank && shown.attachments.length === 0) return
    breaks.current.set(id, {
      known: new Set(entries(id)),
      // Opened after the break, what was asked last can be from after it.
      waited:
        how === 'opening' && !offline.current ? new Set() : lastQueued(id),
      isSaving: attempts(id).length > 0,
      shown,
      confirmed,
    })
    setDraftUnclear(id, !isBlank)
  }, [])

  /** What was sent to the chat since the break. The queue first: a message
   *  only ever moves from there to the others. */
  const readNew = useCallback(
    async (
      id: string,
      { known, waited }: Pick<Break, 'known' | 'waited'>,
    ): Promise<Message[]> => {
      const queued = await readQueued(id, READ_MS)
      for (const limit of TAIL_LIMITS) {
        const { items, hasMore } = await latest.current.newest(id, {
          limit,
          timeoutMs: READ_MS,
        })
        const lastKnown = items
          .map(({ entry_id: e }) => known.has(e))
          .lastIndexOf(true)
        const isAll = !hasMore || lastKnown >= 0
        if (isAll || limit === TAIL_LIMITS.at(-1)) {
          // What stands before one that is known is older than the break.
          const news = [...items.slice(lastKnown + 1), ...queued].filter(
            ({ entry_id: e }) => !waited.has(e),
          )
          return transcriptToMessages(news)
        }
      }
      return []
    },
    [],
  )

  const settle = useCallback(
    async (
      id: string,
      since: Break,
      isCurrent: () => boolean,
      failures: number,
    ) => {
      await Promise.race([latest.current.idle(id), wait(OLD_SAVE_MS)])
      /** The answer of a save from before the break came after all: that is
       *  what the session held. */
      const hasOldSaveArrived = () => {
        if (!since.isSaving || latest.current.attempts(id).length > 0)
          return false
        since.isSaving = false
        since.confirmed = latest.current.confirmed(id)
        return true
      }
      hasOldSaveArrived()
      let meta = await getSession(id)
      let news: { messages: Message[]; asked: DraftContent } | undefined
      let hasLookedAgain = false
      for (let round = 1; ; round++) {
        if (!isCurrent()) return
        if (hasOldSaveArrived()) {
          // What was read may be from before it.
          meta = await getSession(id)
          continue
        }
        const { written, attempts } = latest.current
        if (!meta) {
          forget(id)
          return
        }
        const mine = { ...since.shown, ...written(id) }
        const { draftText = '', draftAttachments: theirs = [] } =
          draftFromMeta(meta)
        const there = { text: draftText, files: draftAttachmentIds(theirs) }
        const facts = {
          here: contentOf(mine),
          confirmed: since.confirmed,
          attempts: attempts(id),
          there,
          kept: latest.current.kept(id),
        }
        const isAsked =
          news && (isSameDraft(news.asked, there) || round > ROUNDS_MOST)
        if (!isAsked && asksIfSent(facts)) {
          news = {
            messages: await readNew(id, since).catch((error: unknown) => {
              if (failures < READ_TRIES) throw error
              return []
            }),
            asked: there,
          }
          // It may hold another draft by now, and this tab too.
          meta = await getSession(id)
          continue
        }
        const wasSent =
          news !== undefined && isDraftSent(facts.here, news.messages)
        const isGone = asksIfSent(facts) && isEmptyDraft(there)
        if (isGone && !wasSent && !hasLookedAgain) {
          hasLookedAgain = true
          await wait(LOOK_AGAIN_MS)
          news = undefined
          meta = await getSession(id)
          continue
        }
        const step = draftAfterBreak(facts, wasSent)
        let draft = mine
        // Only the place of a file can differ now: where it was moved counts.
        const isMovedHere = !standAlike(mine, since.shown)
        if (step === 'done' && !isMovedHere) {
          const attachments = [
            ...(reconcileDraftAttachments(mine.attachments, theirs) ?? []),
            ...mine.attachments.filter((a) => !a.attachmentId),
          ]
          // With the words the places were counted in: a space can differ.
          if (!standAlike({ ...mine, attachments }, mine))
            draft = { text: there.text, attachments }
        }
        if (step === 'take')
          draft = {
            text: there.text,
            attachments: [
              ...(reconcileDraftAttachments(mine.attachments, theirs) ?? []),
              // Not stored yet: only this tab has it.
              ...mine.attachments.filter((a) => !a.attachmentId),
            ],
          }
        if (step === 'join') {
          const text = joinTexts(since.confirmed.text, mine.text, there.text)
          // A file moves with its sentence. Where that is not whole any more,
          // it has no place.
          const moved = (chip: Attachment, words: string) => {
            const start = text.lastIndexOf(words)
            return start < 0 || chip.offset === undefined
              ? withoutPlace(chip)
              : { ...chip, offset: start + chip.offset }
          }
          draft = {
            text,
            attachments: [
              ...(
                reconcileDraftAttachments(
                  mine.attachments,
                  // One both had that is gone here was taken out here.
                  theirs.filter(
                    ({ attachmentId: file }) =>
                      !file ||
                      facts.here.files.includes(file) ||
                      !since.confirmed.files.includes(file),
                  ),
                ) ?? []
              ).map((chip) => {
                const isTheirs = theirs.some(
                  ({ attachmentId: file, offset }) =>
                    file === chip.attachmentId && offset !== undefined,
                )
                return moved(chip, isTheirs ? there.text : mine.text)
              }),
              ...mine.attachments
                .filter(
                  ({ attachmentId: file }) =>
                    !file ||
                    (!there.files.includes(file) &&
                      !since.confirmed.files.includes(file)),
                )
                .map((chip) => moved(chip, mine.text)),
            ],
          }
        }
        const showsAnother =
          draft.text !== mine.text ||
          !isSameDraft(contentOf(draft), contentOf(mine)) ||
          !standAlike(draft, mine)
        filled.current.set(id, draft)
        latest.current.settle(id, draft, there, {
          words: meta.draft ?? '',
          isOwn: step !== 'done' && step !== 'take',
          isKept: step === 'keep',
          showsAnother,
        })
        // Only now: a send that waited must not take the old composer's words.
        forget(id)
        // A file attached in the break has not been stored: it went with it.
        const isOwed =
          step === 'save' ||
          step === 'join' ||
          (step === 'done' && isMovedHere) ||
          hasUnstoredDraftAttachments(draft.attachments)
        if (!isOwed) return
        for (let tries = 1; tries <= SAVE_TRIES; tries++) {
          await latest.current.save(id)
          if (offline.current || latest.current.attempts(id).length === 0)
            return
          await wait(1_000 * tries)
        }
        return
      }
    },
    [forget, readNew],
  )

  const settleSoon = useCallback(
    async (ids: string[]) => {
      await Promise.all(
        ids.map(async (id) => {
          const since = breaks.current.get(id)
          if (!since) return
          const run = Symbol(id)
          since.run = run
          const isCurrent = () =>
            !offline.current &&
            breaks.current.get(id) === since &&
            since.run === run
          // What never gets clear must not keep anybody from sending. But only
          // they decide it: a composer that starts over holds no old Enter.
          const timer = setTimeout(() => {
            if (!isCurrent()) return
            flushSync(() => {
              draftReplaced(id)
              setDraftUnclear(id, false)
            })
          }, RELOAD_HELD_AT_MOST_MS)
          for (let failures = 0; isCurrent(); failures++) {
            try {
              await settle(id, since, isCurrent, failures)
            } catch {
              // Its worker may be coming up: until then nothing is saved here.
              await wait(Math.min(1_000 * 2 ** failures, RETRY_MOST_MS))
            }
          }
          clearTimeout(timer)
        }),
      )
    },
    [settle],
  )

  const lost = useCallback(() => {
    // A page that is only starting has nothing to compare.
    if (!wasConnected.current || offline.current) return
    offline.current = true
    isListOld.current = true
    const { open, touched } = latest.current
    const onScreen = new Set(open())
    for (const id of new Set([...onScreen, ...touched()]))
      note(id, onScreen.has(id) ? 'open' : 'closed')
  }, [note])

  const { connected, returns } = drafts
  // biome-ignore lint/correctness/useExhaustiveDependencies: `returns` is a break that began and ended within one render.
  useEffect(() => {
    if (connected === undefined) return
    if (!connected) {
      lost()
      return
    }
    wasConnected.current = true
    if (!offline.current) return
    offline.current = false
    // A page that loads anew waits for it: what was written in the break is
    // only here.
    holdReload(settleSoon([...breaks.current.keys()]))
  }, [connected, returns, lost, settleSoon])

  return useMemo(() => {
    const holds = (id: string) => {
      if (offline.current) note(id, 'closed')
      return breaks.current.has(id)
    }
    return {
      lost,
      holds,
      settled: async (id) => {
        // Another break can have begun by the time this goes on.
        while (holds(id))
          await new Promise<void>((resolve) => {
            waiting.current.set(id, [
              ...(waiting.current.get(id) ?? []),
              resolve,
            ])
          })
      },
      opened: (id) => {
        const box = latest.current.held(id)
        if (box) filled.current.set(id, box)
        else filled.current.delete(id)
        // It shows what the old list says.
        if (!isListOld.current || breaks.current.has(id)) return
        note(id, 'opening')
        if (!offline.current) void settleSoon([id])
      },
      shown: (id) => breaks.current.get(id)?.shown,
      listed: () => {
        isListOld.current = offline.current
      },
    }
  }, [lost, note, settleSoon])
}
