import { useEffect, useRef, useState } from 'react'
import type { QueuedMessagePreview } from '@/lib/backend/types'
import {
  hasKeptEdits,
  type Left,
  type LostFile,
  takeOverEdits,
  takeOverMessages,
} from '@/lib/outbox'
import type { Attachment } from '@/types/chat'
import { editsInPlace } from './held-queue'
import { cameBack } from './kept-sends'
import { missingFromComposer, type QueuedRow } from './stop-queued'
import type { QueuedEditPayload } from './use-queued-edits'

type Copy = QueuedRow & { attachments: Attachment[] }

/** The harness was asked right before the page went away: it may be storing it still. */
const ASK_AGAIN_MS = 3_000
/** A message that is not on screen by then is not opened for its edit any more. */
const OPEN_WITHIN_MS = 10_000

export interface KeptMessagesOptions {
  /** The chat to look in; `null` while it can't take anything back. */
  conversationId: string | null
  /** It has no session yet: it takes what such a chat that is gone never sent. */
  isNew: boolean
  /** Whether this page shows the chat. */
  isThere: (conversationId: string) => boolean
  /** Whether the harness has the message, `undefined` when nobody can tell. */
  hasMessage?: (
    conversationId: string,
    id: string,
  ) => Promise<boolean | undefined>
  draft: (conversationId: string) => { text: string; attachments: Attachment[] }
  /** Joins it to the draft, in every view of the chat. */
  putBack: (conversationId: string, copy: Copy) => void
  /** The draft still showed a message that was sent. */
  clearDraft: (conversationId: string) => void
  /** Answers whether the draft is saved, files and all. */
  saveDraft: (conversationId: string, onWords?: () => void) => Promise<boolean>
  /** `unsure`: it may have arrived. `lostFiles`: names of files that are gone. */
  tell: (
    conversationId: string,
    copy: Copy,
    unsure: boolean,
    lostFiles: readonly string[],
  ) => void
}

/**
 * Brings back what a page that is gone was still sending: into the composer when the
 * harness never got it, or when nobody can tell. The copy goes once the draft is saved, so
 * another reload loses nothing.
 */
export function useKeptMessages(options: KeptMessagesOptions): void {
  const latest = useRef(options)
  latest.current = options
  const { conversationId, isNew } = options
  useEffect(() => {
    if (conversationId === null) return
    const bringBack = async () => {
      const { isThere } = latest.current
      const left = await takeOverMessages(conversationId, isNew, isThere)
      // The last one first: each goes before what the draft has by then.
      for (const message of left.reverse()) {
        await settle(latest.current, conversationId, message)
      }
    }
    bringBack().catch((error) => {
      if (import.meta.env.DEV) console.warn('[outbox]', error)
    })
  }, [conversationId, isNew])
}

const storedId = (a: Attachment) => a.attachmentId ?? a.id
/** Whether `stored` can be `file`: the session tidies a name, and numbers one it has. It
 *  numbers the file's own name, not the one the chip got beside another of that name. */
function isStoredAs(
  stored: LostFile,
  { name: shown, size, file }: LostFile & { file?: File },
): boolean {
  if (stored.size !== size) return false
  const plain = (name: string) => name.normalize('NFC').trim().toLowerCase()
  const name = plain(stored.name)
  return [shown, file?.name || shown].map(plain).some((had) => {
    if (name === had) return true
    // As the session splits a name: `.tar.gz` and its like whole.
    const end = /^.+?((?:\.tar)?\.[^\s./\\]{1,12})$/.exec(had)?.[1] ?? ''
    const stem = `${had.slice(0, had.length - end.length)}-`
    if (!name.startsWith(stem) || !name.endsWith(end)) return false
    return /^\d+$/.test(name.slice(stem.length, name.length - end.length))
  })
}

/** Those of `files` that none of `stored` can be. Each of those stands for one. */
function notStored(
  files: readonly LostFile[],
  stored: readonly Attachment[],
): LostFile[] {
  const free = [...stored]
  return files.filter((file) => {
    const at = free.findIndex((a) => isStoredAs(a, file))
    if (at >= 0) free.splice(at, 1)
    return at < 0
  })
}

/**
 * What a draft lacks of a message or an edit. Its words are there when that was noted, or
 * when they stand in a paragraph of their own, as they are put back: short ones can stand
 * in any sentence. A file that was stored with the draft stands there under its stored id.
 */
export function missingFromDraft(
  copy: Copy,
  now: { text: string; attachments: Attachment[] },
  wordsSaved = false,
): Copy | null {
  // One that was stored after the copy was made has another id there. Each stands for one.
  const ids = new Set(copy.attachments.map(storedId))
  const others = wordsSaved
    ? now.attachments.filter((a) => !ids.has(storedId(a)))
    : []
  const has = new Set(now.attachments.map(storedId))
  const attachments = copy.attachments.map((a) => {
    const at = has.has(storedId(a))
      ? -1
      : others.findIndex((b) => isStoredAs(b, a))
    const stored = at < 0 ? a : others.splice(at, 1)[0]
    return { ...a, id: storedId(stored) }
  })
  const there = now.attachments.map((a) => ({ id: storedId(a) }))
  if (wordsSaved)
    return missingFromComposer({ ...copy, text: '', attachments }, '', there)
  const own = `\n\n${copy.text.trim()}\n\n`
  const typed = `\n\n${now.text.trim()}\n\n`.includes(own) ? now.text : ''
  return missingFromComposer({ ...copy, attachments }, typed, there)
}

async function settle(
  options: KeptMessagesOptions,
  conversationId: string,
  message: Left,
): Promise<void> {
  const { hasMessage, draft, putBack, clearDraft, saveDraft, tell } = options
  const { id, state, text } = message
  let answer = await hasMessage?.(message.conversationId, id)
  if (answer === false && state === 'out') {
    await new Promise((resolve) => setTimeout(resolve, ASK_AGAIN_MS))
    answer = await hasMessage?.(message.conversationId, id)
  }
  const lost = message.lostFiles ?? []
  // Nobody can tell, and it never went out: then it did not arrive.
  const arrived = answer ?? (state === 'preparing' ? false : undefined)
  // A file that was stored with the draft stands there under its stored id.
  const attachments = message.attachments.map((a) => ({
    ...a,
    id: storedId(a),
  }))
  const now = draft(conversationId)
  if (arrived) {
    // The saved draft can lag behind the send.
    const own = new Set(attachments.map((a) => a.id))
    const free = [...lost]
    const isLost = (a: Attachment) => {
      const at = free.findIndex((file) => isStoredAs(a, file))
      if (at >= 0) free.splice(at, 1)
      return at >= 0
    }
    const isOld =
      now.text.trim() === text.trim() &&
      now.attachments.every((a) => own.has(storedId(a)) || isLost(a))
    if (isOld) clearDraft(conversationId)
    // Not before that is saved, or the next reload finds the old draft again.
    void cameBack(conversationId, message, () => saveDraft(conversationId))
    return
  }
  const copy = { id, text, attachments }
  const missing = missingFromDraft(copy, now, message.wordsSaved)
  if (missing) putBack(conversationId, missing)
  // The saved draft can have one that was stored with it.
  const names = notStored(lost, now.attachments).map((file) => file.name)
  tell(conversationId, copy, arrived === undefined, names)
  void cameBack(conversationId, message, (onWords) =>
    saveDraft(conversationId, onWords),
  )
}

export interface KeptEditOptions {
  /** The chat to look in; `null` while it can't open an edit. */
  conversationId: string | null
  listQueued?: (conversationId: string) => Promise<QueuedMessagePreview[]>
  /** True when the message left the queue unsent. */
  removeQueued?: (conversationId: string, id: string) => Promise<boolean>
  /** The queued messages that can be opened for an edit now. */
  editable: readonly { id: string }[]
  /** Keeps it as this page's edit first: what was left behind goes then. `editor`: where it
   *  was open before. */
  open: (id: string, edit: QueuedEditPayload, editor?: string) => void
  /** `unsure`: its message may still wait in the queue as it was. */
  keepAsDraft: (
    conversationId: string,
    edit: QueuedEditPayload,
    unsure: boolean,
    wordsSaved?: boolean,
  ) => void
  saveDraft: (conversationId: string, onWords?: () => void) => Promise<boolean>
}

/** An edit that waits until its message is on screen. */
interface Waiting {
  conversationId: string
  id: string
  edit: QueuedEditPayload
  left: Left
}

/**
 * Opens the edit of a queued message again that a page that is gone left unsaved. The
 * message itself is still held in the queue for it. An edit that can't be opened goes to
 * the draft, and its message out of the queue, or both would be sent.
 */
export function useKeptEdit(options: KeptEditOptions): void {
  const latest = useRef(options)
  latest.current = options
  const { conversationId, editable } = options
  const waitingRef = useRef<Waiting | null>(null)
  const [waiting, setWaiting] = useState<Waiting | null>(null)
  useEffect(() => {
    if (conversationId === null) return
    let gone = false
    const toDraft = async (
      { id, edit, left }: Omit<Waiting, 'conversationId'>,
      isQueued: boolean,
    ) => {
      const { removeQueued, keepAsDraft, saveDraft } = latest.current
      // Not in the queue any more: the agent has it as it was, or somebody took it out.
      const unsure =
        isQueued &&
        (await removeQueued?.(conversationId, id).then(
          () => false,
          () => true,
        )) !== false
      await left.toDraft(unsure ? 'unsure' : 'edit').catch(() => {})
      keepAsDraft(conversationId, edit, unsure)
      await cameBack(conversationId, left, (onWords) =>
        saveDraft(conversationId, onWords),
      )
    }
    /** Takes the edit that waits, for whoever settles it. */
    const take = () => {
      const edit = waitingRef.current
      waitingRef.current = null
      return edit
    }
    const look = async () => {
      if (!(await hasKeptEdits(conversationId))) return
      // Read first: an edit that is taken over has to be settled.
      const rows = await latest.current.listQueued?.(conversationId)
      if (!rows || gone) return
      // The composer holds one at a time: the last one is what they were at.
      for (const left of (await takeOverEdits(conversationId)).reverse()) {
        const { editOf: id = '', text, attachments } = left
        const edit = { text, attachments }
        if (left.drafted) {
          // It was there before, and what became of its message is settled.
          const { keepAsDraft, saveDraft } = latest.current
          const unsure = left.drafted === 'unsure'
          keepAsDraft(conversationId, edit, unsure, left.wordsSaved)
          void cameBack(conversationId, left, (onWords) =>
            saveDraft(conversationId, onWords),
          )
          continue
        }
        const row = rows.find((row) => row.id === id)
        const opens =
          row?.plain &&
          (row.held || row.afterTurn) &&
          editsInPlace(
            { content: row.text },
            { text: row.text, attachments: [] },
          )
        if (!opens || gone || waitingRef.current) {
          await toDraft({ id, edit, left }, row !== undefined)
          continue
        }
        const next = { conversationId, id, edit, left }
        waitingRef.current = next
        setWaiting(next)
        setTimeout(() => {
          if (waitingRef.current !== next) return
          take()
          void toDraft(next, true)
        }, OPEN_WITHIN_MS)
      }
    }
    look().catch((error) => {
      if (import.meta.env.DEV) console.warn('[outbox]', error)
    })
    return () => {
      gone = true
      const edit = take()
      if (edit) void toDraft(edit, true)
    }
  }, [conversationId])
  useEffect(() => {
    if (!waiting || waitingRef.current !== waiting) return
    if (!editable.some((row) => row.id === waiting.id)) return
    waitingRef.current = null
    latest.current.open(waiting.id, waiting.edit, waiting.left.editor)
    void waiting.left.done().catch(() => {})
  }, [waiting, editable])
}
