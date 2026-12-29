/**
 * What becomes of the kept copy of a message ({@link keepMessage}) that didn't simply
 * arrive. It goes only once something else has the words: the harness, or a draft that is
 * saved, files and all.
 */

import { keepDraftedEdit } from '@/lib/outbox'
import type { QueuedEditPayload } from './use-queued-edits'

const TRY_AGAIN_MS = 500
const TRIES = 30
/** The harness can take a while to store what it was just asked to send. */
const ASK_AGAIN_MS = [3_000, 10_000, 30_000]

interface Copy {
  done: () => void
  /** The draft that is saved has its words, but not all of its files. */
  inDraft?: () => void
}
/** `words`: saved without all of its files. */
export type DraftSaved = 'whole' | 'words' | false

/** By chat: they stand in the composer, and no saved draft has all of them yet. */
const unsaved = new Map<string, Set<Copy>>()
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/** The message is back in the composer. `save` answers how much of the draft is saved. */
export async function cameBack(
  conversationId: string,
  copy: Copy,
  save: () => Promise<DraftSaved>,
): Promise<void> {
  const copies = unsaved.get(conversationId) ?? new Set<Copy>()
  unsaved.set(conversationId, copies.add(copy))
  let noted = false
  for (let i = 0; i < TRIES && copies.has(copy); i += 1) {
    const saved = await save().catch(() => false as const)
    if (saved === 'whole') {
      copies.delete(copy)
      copy.done()
      return
    }
    if (saved === 'words' && !noted && copies.has(copy)) copy.inDraft?.()
    noted ||= saved === 'words'
    await wait(TRY_AGAIN_MS)
  }
}

/** The composer is empty: what came back was sent from there, or thrown away. */
export function composerEmptied(conversationId: string): void {
  const copies = unsaved.get(conversationId)
  unsaved.delete(conversationId)
  for (const copy of copies ?? []) {
    copies?.delete(copy)
    copy.done()
  }
}

/** The edit of a queued message is in the composer now, and kept until that is saved. */
export function editWentToDraft(
  conversationId: string,
  queuedId: string,
  edit: QueuedEditPayload,
  why: 'edit' | 'unsure',
  save: () => Promise<DraftSaved>,
): void {
  const copy = keepDraftedEdit(conversationId, queuedId, edit, why)
  void cameBack(conversationId, copy, save)
}

/** The send ended without a word on the message, after a Stop say: asks for it until the
 *  harness has it. Until then a reload asks. */
export async function askWhetherArrived(
  copy: Copy & { readonly open: boolean },
  arrived: () => Promise<boolean | undefined>,
): Promise<void> {
  for (const ms of ASK_AGAIN_MS) {
    await wait(ms)
    if (!copy.open) return
    if (await arrived().catch(() => undefined)) {
      copy.done()
      return
    }
  }
}
