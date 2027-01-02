import { type RefObject, useCallback, useEffect, useMemo, useRef } from 'react'
import {
  carriedPlacing,
  type DraftAttachmentStore,
  type DraftPlacing,
  draftAttachmentIds,
  draftFromMeta,
  placesOf,
  reconcileDraftAttachments,
} from '@/lib/attachments/draft-attachments'
import type { KeptDraft } from '@/lib/draft-after-break'
import { joinFiles, joinTexts } from '@/lib/join-drafts'
import { replaceLiveDraft } from '@/lib/live-drafts'
import { getSession } from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import type { DraftContent } from '@/lib/unsent-elsewhere'
import type { Attachment, Conversation } from '@/types/chat'
import type { SavedDraft } from './use-conversations'

/** After such a pause the next key may be the first since another browser. */
const PAUSE_MS = 5_000

const isEmpty = ({ text, files }: DraftContent) =>
  !text.trim() && files.length === 0

/** Where a draft's files stand in its words, to compare. An older browser saves
 *  no place. */
const spotsOf = (files: readonly Attachment[]) =>
  files
    .filter(({ offset }) => offset !== undefined)
    .map(({ attachmentId, offset }) => `${attachmentId}@${offset}`)
    .join()

/**
 * Saving a draft makes no event, so what another browser wrote in a chat is
 * looked up when the chat is opened here, when the person comes back to this
 * window, and at the first key after a pause: a window that kept the focus
 * while they wrote on their phone hears of nothing else. The composer shows it, before the first key would save an
 * older text over it. What is written here until the answer comes is kept
 * with it (`joinTexts`).
 *
 * One that is empty there takes away only what was sent (`follow`): it may
 * have been emptied by a browser that never knew this draft.
 */
export function useDraftCatchUp({
  enabled,
  watched,
  conversationsRef,
  draftTextsRef,
  draftPlacingRef,
  draftAttachmentsRef,
  loadedDraftFilesRef,
  writtenHereRef,
  keptDraftsRef,
  lastSavedDraftRef,
  isSaving,
  setConversations,
  save,
  follow,
  read,
}: {
  enabled: boolean
  /** The chats that are open in this window (server-backed ones). */
  watched: readonly string[]
  conversationsRef: RefObject<Conversation[]>
  draftTextsRef: RefObject<Map<string, string>>
  /** Where each draft's files stand in its text. */
  draftPlacingRef: RefObject<Map<string, DraftPlacing>>
  draftAttachmentsRef: RefObject<DraftAttachmentStore>
  /** What each draft came with, before the composer reported its own chips. */
  loadedDraftFilesRef: RefObject<Map<string, Attachment[]>>
  /** The chats a person wrote in here. */
  writtenHereRef: RefObject<Set<string>>
  /** Those that stayed after a break; see `KeptDraft`. */
  keptDraftsRef: RefObject<Map<string, KeptDraft>>
  lastSavedDraftRef: RefObject<Map<string, SavedDraft>>
  /** Something in the composer hasn't reached the session yet. */
  isSaving: (id: string) => boolean
  setConversations: (change: (list: Conversation[]) => Conversation[]) => void
  save: (id: string, draft: { text: string; attachmentIds: string[] }) => void
  follow: (id: string, meta: SessionMeta) => Promise<void>
  /** That is what the session holds, also where a save got no answer. */
  read: (id: string, there: DraftContent) => void
}) {
  /** What this tab saved while a read was under way, by chat. A read whose
   *  entry is gone belongs to a connection that is. */
  const written = useRef(new Map<string, Set<string>>())
  const noteSaved = useCallback((id: string, text: string) => {
    written.current.get(id)?.add(text)
  }, [])
  /** The draft of the session that each open composer was filled with. A list
   *  that is read again changes the conversation, not the composer. */
  const filled = useRef(new Map<string, DraftContent>())
  /** The places of the files in each session's draft when it was last read: the
   *  composer's own chips don't tell, and it stays when a chat is closed. */
  const places = useRef(new Map<string, string>())
  /** What the open composer of a chat was filled with. */
  const shown = useCallback((id: string) => filled.current.get(id), [])
  /** It was emptied: a read under way compares with older words. */
  const emptied = useCallback((id: string) => {
    written.current.delete(id)
    if (filled.current.has(id)) filled.current.set(id, { text: '', files: [] })
  }, [])
  /** When a key was last pressed in each chat, or its draft was read. */
  const lastKey = useRef(new Map<string, number>())

  const latest = useRef({ isSaving, save, follow, read })
  useEffect(() => {
    latest.current = { isSaving, save, follow, read }
  })

  const catchUp = useCallback(
    async (id: string, isWrittenOn = false) => {
      const chatNow = () => conversationsRef.current.find((c) => c.id === id)
      const filesOf = (chat: Conversation) =>
        draftAttachmentsRef.current.get(id) ?? chat.draftAttachments ?? []
      const chat = chatNow()
      // Words on their way there are newer than anything it holds.
      if (!chat || chat.draft || written.current.has(id)) return
      if (latest.current.isSaving(id)) return
      const first = filled.current.get(id)
      const saved = lastSavedDraftRef.current.get(id)
      // A copy that stayed gives way to a newer draft, unless somebody is
      // writing in it: then it is theirs, and the session had none of it.
      const before: DraftContent =
        keptDraftsRef.current.get(id) === 'copy' && !isWrittenOn
          ? {
              text: draftTextsRef.current.get(id) ?? '',
              files: draftAttachmentIds(filesOf(chat)),
            }
          : {
              text: saved?.text ?? first?.text ?? '',
              files: saved?.attachmentIds ?? first?.files ?? [],
            }
      const ours = new Set<string>()
      written.current.set(id, ours)
      lastKey.current.set(id, Date.now())
      let current = true
      const meta = await getSession(id).finally(() => {
        current = written.current.get(id) === ours
        if (current) written.current.delete(id)
      })
      const open = chatNow()
      if (!current || !meta || !open || open.draft) return
      // As the composer has it: a file's place is no part of the words.
      const held = draftFromMeta(meta)
      const parked = held.draftAttachments ?? []
      const there: DraftContent = {
        text: held.draftText ?? '',
        files: draftAttachmentIds(parked),
      }
      if (ours.size === 0) latest.current.read(id, there)
      const known = places.current.get(id)
      const spots = spotsOf(parked)
      places.current.set(id, spots)
      // What this tab saved last, marks and all: nobody else wrote since.
      const words = meta.draft ?? ''
      const isSaved =
        saved?.words === words && there.files.join() === before.files.join()
      const moved =
        spots !== '' &&
        (saved?.words !== undefined || (known !== undefined && spots !== known))
      const here = filesOf(open)
      const mine = draftTextsRef.current.get(id) ?? before.text
      if (isEmpty(there)) return latest.current.follow(id, meta)
      if (
        isSaved ||
        ours.has(words) ||
        ((there.text === before.text ||
          (!there.text.trim() && !before.text.trim())) &&
          there.files.join() === before.files.join() &&
          // Of words written on here since, only this browser knows the places.
          !(moved && mine === there.text))
      )
        return

      const wrote = ours.size > 0 || latest.current.isSaving(id)
      const text = joinTexts(before.text, mine, there.text)
      const files = joinFiles(
        before.files,
        here,
        reconcileDraftAttachments(here, parked) ?? [],
      )
      draftTextsRef.current.set(id, text)
      // Of words that are still as they stand here, only this tab knows them.
      const isOurs = text !== there.text && text === mine
      if (!isOurs) {
        const theirs = { text: there.text, places: placesOf(files) }
        const placing = carriedPlacing(theirs, text)
        if (placing) draftPlacingRef.current.set(id, placing)
        else draftPlacingRef.current.delete(id)
      }
      draftAttachmentsRef.current.delete(id)
      draftAttachmentsRef.current.set(id, files)
      filled.current.set(id, there)
      keptDraftsRef.current.delete(id)
      const ids = draftAttachmentIds(files)
      const more =
        wrote || text !== there.text || ids.join() !== there.files.join()
      // A save from here may have gone over theirs: only the next one tells.
      if (more) lastSavedDraftRef.current.delete(id)
      else {
        writtenHereRef.current.delete(id)
        lastSavedDraftRef.current.set(id, {
          text: there.text,
          words,
          attachmentIds: [...there.files],
        })
      }
      setConversations((list) =>
        list.map((c) =>
          c.id === id
            ? {
                ...c,
                draftText: there.text || undefined,
                draftAttachments: files.length > 0 ? files : undefined,
              }
            : c,
        ),
      )
      replaceLiveDraft(id, text)
      if (more) latest.current.save(id, { text, attachmentIds: ids })
    },
    [
      conversationsRef,
      draftAttachmentsRef,
      draftPlacingRef,
      draftTextsRef,
      keptDraftsRef,
      lastSavedDraftRef,
      writtenHereRef,
      setConversations,
    ],
  )

  const looked = useRef<ReadonlySet<string>>(new Set())
  const signature = JSON.stringify(watched)
  useEffect(() => {
    const open = JSON.parse(signature) as string[]
    for (const id of filled.current.keys())
      if (!open.includes(id)) {
        filled.current.delete(id)
        lastKey.current.delete(id)
      }
    for (const id of open) {
      const chat = conversationsRef.current.find((c) => c.id === id)
      if (!chat || filled.current.has(id)) continue
      // What the composer is filled with now, else what was read last, else
      // what the draft came with: an open composer has reported its chips.
      const shown = spotsOf(chat.draftAttachments ?? [])
      const first = spotsOf(loadedDraftFilesRef.current.get(id) ?? [])
      const known = shown || places.current.get(id) || first
      if (known) places.current.set(id, known)
      const files = draftAttachmentsRef.current.get(id) ?? chat.draftAttachments
      filled.current.set(id, {
        text: draftTextsRef.current.get(id) ?? chat.draftText ?? '',
        files: draftAttachmentIds(files ?? []),
      })
    }
    if (!enabled) {
      // Who knows what was written while there was no connection.
      looked.current = new Set()
      written.current.clear()
      return
    }
    const look = (ids: readonly string[]) => {
      // Not to be had now: the chat keeps what it has, as before.
      for (const id of ids) void catchUp(id).catch(() => undefined)
    }
    look(open.filter((id) => !looked.current.has(id)))
    looked.current = new Set(open)
    const back = () => {
      if (document.visibilityState === 'visible') look(open)
    }
    window.addEventListener('focus', back)
    document.addEventListener('visibilitychange', back)
    return () => {
      window.removeEventListener('focus', back)
      document.removeEventListener('visibilitychange', back)
    }
  }, [
    enabled,
    signature,
    catchUp,
    conversationsRef,
    draftAttachmentsRef,
    draftTextsRef,
    loadedDraftFilesRef,
  ])

  /** The text of a composer is about to change. */
  const beforeKey = useCallback(
    (id: string) => {
      const now = Date.now()
      const last = lastKey.current.get(id) ?? 0
      lastKey.current.set(id, now)
      // One that stayed after a break is saved for the first time again: what
      // the session holds by now is not known, however short the pause.
      const isSoon = now - last < PAUSE_MS && !keptDraftsRef.current.has(id)
      if (isSoon || !looked.current.has(id)) return
      void catchUp(id, true).catch(() => undefined)
    },
    [catchUp, keptDraftsRef],
  )
  /** An open composer was filled again, with what the session holds now. */
  const refilled = useCallback((id: string, there: DraftContent) => {
    if (filled.current.has(id)) filled.current.set(id, there)
  }, [])
  return useMemo(
    () => ({ beforeKey, noteSaved, shown, emptied, refilled }),
    [beforeKey, noteSaved, shown, emptied, refilled],
  )
}
