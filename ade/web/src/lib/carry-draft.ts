/**
 * A new chat's unsent words, files and choices, taken along to another
 * engine: written there as the draft of a new chat and read back, so the
 * box here is emptied only once they are safely over.
 *
 * It speaks to the other engine through the `call` it is given; the page's
 * own client stays on the engine this tab is on.
 */

import type { Attachment } from '@/types/chat'
import type { CallFn } from './attachments/shared'
import { uploadAttachments } from './attachments/store'
import type { Carry } from './engine-switch'
import {
  DEFAULT_HARNESS_ID,
  HARNESS_LIST_FN,
  harnessPickable,
  parseHarnessCatalog,
} from './harnesses'
import { isMissingFunctionError, type SetDraftResponse } from './sessions/api'
import type { SessionMeta } from './sessions/types'

export interface CarriedDraft {
  /** The new chat's id over there. "Try again" keeps it, so an answer that
   *  got lost never leaves the words in two chats. */
  sessionId: string
  text: string
  attachments: readonly Attachment[]
  title: string
  /** The person named it: no harness renames it. */
  titleManual?: boolean
  /** Who runs the chat, when the other engine has it too. */
  harness: string
  /** What belongs to that harness: model, effort, speed. */
  metadata: Record<string, unknown>
}

/**
 * How the new chat is created over there: with the harness picked here and
 * its model, or with what that engine starts a chat on when it doesn't have
 * that harness ready.
 */
async function creation(
  { harness, metadata, titleManual }: CarriedDraft,
  call: CallFn,
): Promise<{ metadata: Record<string, unknown>; harness?: string }> {
  const catalog = await call(HARNESS_LIST_FN, {}).then(
    parseHarnessCatalog,
    (error) => {
      // An engine from before the catalogue: every chat is iii's.
      if (isMissingFunctionError(error)) return null
      throw error
    },
  )
  const there = catalog
    ? catalog.harnesses.some((h) => h.id === harness && harnessPickable(h))
    : harness === DEFAULT_HARNESS_ID
  const runs = there ? harness : (catalog?.default ?? DEFAULT_HARNESS_ID)
  return {
    metadata: {
      surface: 'console',
      ...(there ? metadata : {}),
      // The words may change over there: this title only holds the place.
      ...(titleManual ? { title_manual: true } : { title_by: 'client' }),
    },
    ...(catalog ? { harness: runs } : {}),
  }
}

/**
 * Write the draft over there and make sure all of it arrived. Throws a
 * sentence for the person when it didn't; `dropCarried` then takes back what
 * was begun. `onStored` hears the id of every file that was kept there.
 */
export async function carryDraft(
  draft: CarriedDraft,
  call: CallFn,
  onStored: (attachmentId: string) => void = () => {},
): Promise<void> {
  const stored: string[] = []
  // Nothing is written for a file whose bytes this tab doesn't have.
  const missing = draft.attachments.find((a) => !a.file)
  if (missing) {
    throw new Error(`${missing.name} can’t come along. Remove it first.`)
  }
  const { meta } = (await call('session::ensure', {
    session_id: draft.sessionId,
    title: draft.title,
    kind: 'user',
    ...(await creation(draft, call)),
  }).catch((error) => {
    throw isMissingFunctionError(error)
      ? new Error('That engine has no chat yet. Add the harness there first.')
      : error
  })) as { meta: SessionMeta }
  if (meta.message_count > 0) {
    throw new Error('That chat has started already.')
  }
  // One at a time: the first that is refused ends it.
  for (const { attachmentId: _here, ...file } of draft.attachments) {
    const { uploaded, failures } = await uploadAttachments(
      draft.sessionId,
      [file],
      call,
    )
    const failed = failures[0]
    if (failed) {
      throw new Error(
        `${failed.name} couldn’t be stored there: ${failed.reason}.`,
      )
    }
    for (const { attachmentId } of uploaded) {
      stored.push(attachmentId)
      onStored(attachmentId)
    }
  }
  const kept = (await call('session::set-draft', {
    session_id: draft.sessionId,
    ...(draft.text ? { draft: draft.text } : {}),
    attachment_ids: stored,
  })) as SetDraftResponse
  // A session-manager from before parked files answers without them.
  const files = kept.attachments ?? []
  if (
    !sameText(kept.draft, draft.text) ||
    files.length !== stored.length ||
    files.some((file, i) => file.attachment_id !== stored[i])
  ) {
    throw new Error('What you wrote didn’t arrive whole.')
  }
}

/** The store clears whitespace-only drafts and keeps all other text intact. */
function sameText(a: string | null | undefined, b: string): boolean {
  return (a ?? '') === b || (!a?.trim() && !b.trim())
}

// Not `#/chat/<id>`: that is the address of a chat itself, which has to stay for
// a reload. This one is read once and dropped.
const CARRIED_HASH = '#/carried-chat/'

/**
 * The new chat of this page, ready to go along with a switch. `read` is asked
 * each time it is written, so "Try again" takes what is in the box then.
 * `left` lets go of the words here once the page is really going.
 */
export function carryChat(
  read: () => Omit<CarriedDraft, 'sessionId'>,
  left: (text: string) => void,
): Carry {
  const sessionId = crypto.randomUUID()
  let written = read()
  // Everything it ever wrote: a take-back that failed leaves an earlier try.
  const texts = new Set<string>()
  const stored = new Set<string>()
  const names = (draft: typeof written) =>
    draft.attachments.map((file) => file.id).join(' ')
  const changed = () => {
    const now = read()
    return now.text !== written.text || names(now) !== names(written)
  }
  return {
    write: (call) => {
      written = read()
      texts.add(written.text)
      return carryDraft({ ...written, sessionId }, call, (id) => stored.add(id))
    },
    undo: (call) => dropCarried(sessionId, texts, stored, call),
    changed,
    hash: `${CARRIED_HASH}${sessionId}`,
    left: () => {
      // The page may have waited for a reload since the last check.
      if (!changed()) left(written.text)
    },
  }
}

/** The chat this page was opened for, from its address. */
export function carriedChatId(hash: string): string | null {
  const id = hash.startsWith(CARRIED_HASH)
    ? hash.slice(CARRIED_HASH.length)
    : ''
  return /^[\w-]+$/.test(id) ? id : null
}

/** Take the chat back out over there; the person stays here after all. One
 *  that was sent or changed over there since is somebody's: it stays. */
export async function dropCarried(
  sessionId: string,
  texts: ReadonlySet<string>,
  stored: ReadonlySet<string>,
  call: CallFn,
): Promise<void> {
  const found = (await call('session::get', { session_id: sessionId })) as {
    meta: SessionMeta
  } | null
  if (!found) return
  const { message_count, draft, draft_attachments = [] } = found.meta
  const ours =
    message_count === 0 &&
    (!draft || [...texts].some((text) => sameText(draft, text))) &&
    draft_attachments.every((file) => stored.has(file.attachment_id))
  if (ours) await call('session::delete', { session_id: sessionId })
}
