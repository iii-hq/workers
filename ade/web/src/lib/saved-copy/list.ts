/**
 * The chat list as this browser keeps it. Every field that is saved is named
 * here: a new one on `Conversation` stays out until somebody adds it.
 *
 * Left out on purpose: the unsent draft and its attachments, the system
 * prompt and everything else in the metadata, and what a chat was doing. A
 * chat that was working when it was saved must not look busy from a copy.
 * Secrets with a known shape are masked in the titles.
 */

import type { Conversation } from '@/types/chat'
import type { SessionKind, SessionMeta } from '../sessions/types'
import { maskedOrNothing } from './mask'

/** As many as `session::list` brings. */
const ROWS = 200

/** Where a row stands in the list, and who named it. */
const PLACE = [
  'parent_session_id',
  'side_chat_of',
  'side_chat_keep',
  'project_id',
  'depth',
  'title_manual',
  'title_by',
] as const

export interface SavedListRow {
  session_id: string
  title: string
  kind?: SessionKind
  harness?: string
  created_at: number
  updated_at: number
  metadata: Record<string, unknown>
}

/** The rows on screen, without the new chat nobody has sent yet. */
export function savedListRows(
  conversations: readonly Conversation[],
): SavedListRow[] {
  const rows = conversations
    .filter((conversation) => !conversation.draft)
    .sort((a, b) => b.updatedAt - a.updatedAt)
    .slice(0, ROWS)
  return rows.flatMap((conversation) => {
    const title = maskedOrNothing(conversation.title)
    if (title === undefined) return []
    const metadata: Record<string, unknown> = {}
    for (const key of PLACE) {
      const value = conversation.sessionMetadata?.[key]
      if (value !== undefined && typeof value !== 'object')
        metadata[key] = value
    }
    if (conversation.projectId) metadata.project_id = conversation.projectId
    if (conversation.workingDir)
      metadata.fs_scope = { root: conversation.workingDir }
    return {
      session_id: conversation.id,
      title,
      ...(conversation.kind ? { kind: conversation.kind } : {}),
      ...(conversation.harness ? { harness: conversation.harness } : {}),
      created_at: conversation.createdAt,
      updated_at: conversation.updatedAt,
      metadata,
    }
  })
}

/** A saved row as the list reads it: a chat that is doing nothing. */
export function metaFromSavedRow(row: SavedListRow): SessionMeta {
  // `message_count: 1`: it was sent, so it reads as a chat, not as a draft.
  return { ...row, description: '', status: 'idle', message_count: 1 }
}
