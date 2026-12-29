import { useCallback, useEffect, useMemo, useRef } from 'react'
import {
  draftAttachmentIds,
  draftAttachmentsFromMeta,
  reconcileDraftAttachments,
} from '@/lib/attachments/draft-attachments'
import {
  asksIfSent,
  type DraftContent,
  draftAfterBreak,
  isDraftSent,
  isEmptyDraft,
  isSameDraft,
  joinTexts,
} from '@/lib/draft-after-break'
import { holdReload } from '@/lib/reload-hold'
import { fetchTranscriptTail, getSession } from '@/lib/sessions/api'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { Attachment } from '@/types/chat'

/** A read that takes longer is tried again. */
const READ_MS = 10_000
const RETRY_MOST_MS = 30_000
/** How long a save from before the break may still take. */
const OLD_SAVE_MS = 3_000
/** The newest messages; further back only when none of them is known. */
const TAIL_LIMITS = [15, 200]

/** A chat's draft, as this tab holds it. */
export interface HeldDraft {
  text: string
  attachments: Attachment[]
}

interface Break {
  /** The entries an open chat had when the connection went. A closed one hears
   *  of no new ones, so it can't tell them from old ones. */
  known: ReadonlySet<string> | undefined
  /** What its composer showed then: reading the list again changes the chat's
   *  own copy, not the composer. */
  shown: HeldDraft
  confirmed: DraftContent
  /** The settling that counts: a second break begins another. */
  run?: symbol
}

const contentOf = ({ text, attachments }: HeldDraft): DraftContent => ({
  text,
  files: draftAttachmentIds(attachments),
})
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
  /** Resolves when no save or upload of the chat is on its way. */
  idle: (id: string) => Promise<unknown>
  /** The chat's draft is `draft` now, and the session holds `confirmed`. The
   *  composer has to start over when it `shows` another one. */
  settle: (
    id: string,
    draft: HeldDraft,
    confirmed: DraftContent,
    showsAnother: boolean,
  ) => void
  /** Save the chat's draft; resolves once it was tried. */
  save: (id: string) => Promise<unknown>
}): { holds: (id: string) => boolean } {
  const latest = useRef(drafts)
  latest.current = drafts
  const breaks = useRef(new Map<string, Break>())
  const wasConnected = useRef(false)
  const offline = useRef(false)

  const note = useCallback((id: string) => {
    const { held, confirmed, attempts, entries, open } = latest.current
    const shown = held(id)
    if (!shown || breaks.current.has(id)) return
    const isOpen = [...open()].includes(id)
    const isBlank = [contentOf(shown), confirmed(id), ...attempts(id)].every(
      isEmptyDraft,
    )
    // Nothing of a closed chat could be wrong or lost: the list brings it.
    if (!isOpen && isBlank && shown.attachments.length === 0) return
    breaks.current.set(id, {
      known: isOpen ? new Set(entries(id)) : undefined,
      shown,
      confirmed: confirmed(id),
    })
  }, [])

  /** The chat's newest messages from after the break, and whether that is all
   *  of them. */
  const readNew = useCallback(async (id: string, known: Break['known']) => {
    for (const limit of TAIL_LIMITS) {
      const tail = await fetchTranscriptTail(id, { limit, timeoutMs: READ_MS })
      const isAll =
        !tail.hasMore || tail.items.some((item) => known?.has(item.entry_id))
      if (isAll || limit === TAIL_LIMITS.at(-1)) {
        const items = tail.items.filter((item) => !known?.has(item.entry_id))
        return { messages: transcriptToMessages(items), isAll }
      }
    }
  }, [])

  const settle = useCallback(
    async (id: string, since: Break, isCurrent: () => boolean) => {
      await Promise.race([latest.current.idle(id), wait(OLD_SAVE_MS)])
      const meta = await getSession(id)
      let news: Awaited<ReturnType<typeof readNew>>
      for (;;) {
        if (!isCurrent()) return
        const { written, attempts } = latest.current
        if (!meta) {
          breaks.current.delete(id)
          return
        }
        const mine = { ...since.shown, ...written(id) }
        const theirs = draftAttachmentsFromMeta(meta) ?? []
        const there = {
          text: meta.draft ?? '',
          files: draftAttachmentIds(theirs),
        }
        const facts = {
          here: contentOf(mine),
          confirmed: since.confirmed,
          attempts: attempts(id),
          there,
        }
        if (!news && asksIfSent(facts)) {
          // Whoever writes on meanwhile is asked again with what is new.
          news = await readNew(id, since.known)
          continue
        }
        const wasSent = news && isDraftSent(facts.here, news.messages)
        const step = draftAfterBreak(
          facts,
          wasSent || (news?.isAll ? false : undefined),
        )
        breaks.current.delete(id)
        let draft = mine
        if (step === 'take')
          draft = {
            text: there.text,
            attachments: [
              ...(reconcileDraftAttachments(mine.attachments, theirs) ?? []),
              // Not stored yet: only this tab has it.
              ...mine.attachments.filter((a) => !a.attachmentId),
            ],
          }
        if (step === 'join')
          draft = {
            text: joinTexts(since.confirmed.text, mine.text, there.text),
            attachments: [
              ...theirs,
              ...mine.attachments.filter(
                ({ attachmentId: file }) =>
                  !file ||
                  (!there.files.includes(file) &&
                    !since.confirmed.files.includes(file)),
              ),
            ],
          }
        const showsAnother =
          draft.text !== mine.text ||
          !isSameDraft(contentOf(draft), contentOf(mine))
        latest.current.settle(id, draft, there, showsAnother)
        if (step === 'save' || step === 'join') await latest.current.save(id)
        return
      }
    },
    [readNew],
  )

  const settleAll = useCallback(async () => {
    await Promise.all(
      [...breaks.current].map(async ([id, since]) => {
        const run = Symbol(id)
        since.run = run
        const isCurrent = () =>
          !offline.current &&
          breaks.current.get(id) === since &&
          since.run === run
        for (let failures = 0; isCurrent(); failures++) {
          try {
            await settle(id, since, isCurrent)
          } catch {
            // Its worker may be coming up: until then nothing is saved here.
            await wait(Math.min(1_000 * 2 ** failures, RETRY_MOST_MS))
          }
        }
      }),
    )
  }, [settle])

  const { connected } = drafts
  useEffect(() => {
    if (connected === undefined) return
    if (!connected) {
      // A page that is only starting has nothing to compare.
      if (!wasConnected.current) return
      offline.current = true
      const { open, touched } = latest.current
      for (const id of new Set([...open(), ...touched()])) note(id)
      return
    }
    wasConnected.current = true
    if (!offline.current) return
    offline.current = false
    // A page that loads anew waits for it: what was written in the break is
    // only here.
    holdReload(settleAll())
  }, [connected, note, settleAll])

  const holds = useCallback(
    (id: string) => {
      // A chat that was opened since the connection went.
      if (offline.current) note(id)
      return breaks.current.has(id)
    },
    [note],
  )
  return useMemo(() => ({ holds }), [holds])
}
