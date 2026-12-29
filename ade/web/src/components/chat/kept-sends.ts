/**
 * What becomes of the kept copy of a message ({@link keepMessage}) that didn't simply
 * arrive. It goes only once something else has the words: the harness, or a draft that is
 * saved, files and all.
 */

import { forgetEdit, keepEdit } from '@/lib/outbox'
import type { QueuedEditPayload } from './use-queued-edits'

const TRY_AGAIN_MS = 500
const TRIES = 30
/** The harness can take a while to store what it was just asked to send. */
const ASK_AGAIN_MS = [3_000, 10_000, 30_000]

interface Copy {
  done: () => void
}

/** By chat: they stand in the composer, and no saved draft has all of them yet. */
const unsaved = new Map<string, Set<Copy>>()
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/** The message is back in the composer. `save` answers whether the draft is saved whole. */
export async function cameBack(
  conversationId: string,
  copy: Copy,
  save: () => Promise<boolean>,
): Promise<void> {
  const copies = unsaved.get(conversationId) ?? new Set<Copy>()
  unsaved.set(conversationId, copies.add(copy))
  for (let i = 0; i < TRIES && copies.has(copy); i += 1) {
    if (await save().catch(() => false)) {
      copies.delete(copy)
      copy.done()
      return
    }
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

/** Edits of queued messages that ended in the composer, by message. */
const drafted = new Set<string>()

/** The edit of a queued message is in the composer now, and kept until that is saved. Its
 *  end can be told before or after this ({@link editIsOver}). */
export function editWentToDraft(
  conversationId: string,
  queuedId: string,
  edit: QueuedEditPayload,
  save: () => Promise<boolean>,
): void {
  drafted.add(queuedId)
  keepEdit(conversationId, queuedId, edit)
  const done = () => {
    drafted.delete(queuedId)
    forgetEdit(queuedId)
  }
  void cameBack(conversationId, { done }, save)
}

/** The edit was saved, sent or given up, unless it went to the draft. */
export function editIsOver(queuedId: string): void {
  if (!drafted.has(queuedId)) forgetEdit(queuedId)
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
