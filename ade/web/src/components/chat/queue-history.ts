import type { Attachment } from '@/types/chat'

/** One browsable queued message (this tab's drafts, oldest→newest). */
export interface QueuedForEdit {
  id: string
  text: string
  attachments: Attachment[]
}

/** What the composer should load into the editor, or `null` = null-id live draft. */
export interface HistoryTarget {
  id: string | null
  text: string
  attachments: Attachment[]
}

export type HistoryNavResult =
  /** Let the arrow do its normal caret move. */
  | { kind: 'noop' }
  /** Replace the editor with this message ('' text = back to a live draft). */
  | { kind: 'load'; target: HistoryTarget }

/**
 * Whether the editor holds nothing of the person's own: blank for a live
 * draft, or exactly the browsed message unedited (text and chips).
 */
function isPristine(
  list: QueuedForEdit[],
  browseId: string | null,
  current: string,
  currentAttachments: readonly Attachment[],
): boolean {
  const browsed = browseId ? list.find((m) => m.id === browseId) : undefined
  const originalAttachments = browsed?.attachments ?? []
  const sameChips =
    currentAttachments.length === originalAttachments.length &&
    currentAttachments.every((a, i) => a.id === originalAttachments[i]?.id)
  return browseId === null
    ? current === ''
    : // A file's chip brings a blank of its own.
      current.trim() === (browsed?.text ?? '').trim() && sameChips
}

/**
 * Jump straight to one queued message (the strip's Edit). A draft is no
 * obstacle: the composer sets it aside and brings it back afterwards
 * (`draftToReturn`). `noop` when another queued message is being changed,
 * which would be lost, or this one is not browsable (gone, or already the
 * one in the editor).
 */
export function queuedTargetFor(
  list: QueuedForEdit[],
  browseId: string | null,
  current: string,
  targetId: string,
  currentAttachments: readonly Attachment[] = [],
): HistoryNavResult {
  if (browseId === targetId) return { kind: 'noop' }
  if (
    browseId !== null &&
    !isPristine(list, browseId, current, currentAttachments)
  ) {
    return { kind: 'noop' }
  }
  const target = list.find((m) => m.id === targetId)
  return target ? { kind: 'load', target } : { kind: 'noop' }
}

/**
 * Pure ↑/↓ queue-history navigation. `browseId` is the message the editor
 * currently holds (`null` = a live draft); `current` is the editor's text
 * and `currentAttachments` its chips.
 *
 * Navigation only happens while the editor is *pristine* — blank for a live
 * draft, or exactly the browsed message unedited (text and chips) — so an
 * in-progress edit, an attachment-only one included, and
 * caret moves within it are never clobbered. ↑ goes older (from a blank
 * composer, enters at the newest); ↓ goes newer (past the newest, exits to a
 * blank draft). Ends of the range that can't advance are `noop`.
 */
export function nextHistoryTarget(
  list: QueuedForEdit[],
  browseId: string | null,
  current: string,
  direction: 'up' | 'down',
  currentAttachments: readonly Attachment[] = [],
): HistoryNavResult {
  if (!isPristine(list, browseId, current, currentAttachments)) {
    return { kind: 'noop' }
  }

  const load = (target: HistoryTarget): HistoryNavResult => ({
    kind: 'load',
    target,
  })
  const idx = browseId ? list.findIndex((m) => m.id === browseId) : -1

  if (direction === 'up') {
    if (browseId === null) {
      const newest = list[list.length - 1]
      return newest ? load(newest) : { kind: 'noop' }
    }
    const older = idx > 0 ? list[idx - 1] : null
    return older ? load(older) : { kind: 'noop' }
  }

  // down
  if (browseId === null) return { kind: 'noop' }
  const newer = idx >= 0 && idx < list.length - 1 ? list[idx + 1] : null
  if (newer) return load(newer)
  return load({ id: null, text: '', attachments: [] })
}

/** The person's own draft: its text and files. */
export interface ComposerDraft {
  text: string
  attachments: Attachment[]
}

/**
 * The draft to put back once a queued message has left the editor. `stored` is
 * what the chat keeps of it: a file may have got its id there meanwhile, or
 * words that could not be sent have joined it. `aside` is how it stood in the
 * editor, which knows where each file sits in the text.
 */
export function draftToReturn(
  aside: ComposerDraft | null,
  stored: ComposerDraft | undefined,
): ComposerDraft {
  if (!stored) return aside ?? { text: '', attachments: [] }
  if (aside?.text.trim() !== stored.text.trim()) return stored
  const places = new Map(aside.attachments.map((a) => [a.id, a.offset]))
  // Places count from the first word, the text keeps the blanks before it.
  const lead = stored.text.length - stored.text.trimStart().length
  return {
    text: stored.text,
    attachments: stored.attachments.map((a) => {
      const place = places.get(a.id)
      return place === undefined ? a : { ...a, offset: place + lead }
    }),
  }
}
