/**
 * "Conversation details" (chat-projects §1.3.5): what the dialog edits, and
 * the one `session::patch-meta` its Save writes.
 *
 * - A changed name sets `title_manual` (the agent never renames it, D13).
 * - The project is not metadata the dialog writes: a changed project is a
 *   `harness::projects::assign`, which also moves subagents and sidechats.
 * - The Claude Code account (phase 4, §4.3.5) writes `claude_account`: an
 *   account id pins the conversation, `"global"` follows the global, and the
 *   project's choice removes the key.
 * - Auto-compact (phase 3, §3.3.4) writes `autocompact`: `{mode: "tokens",
 *   tokens}` or `{mode: "off"}`; the project's (or the global) choice
 *   removes the key, which reads as `inherit`.
 */
import {
  type AutocompactSetting,
  autocompactOf,
  sameSetting,
} from '@/lib/autocompact'
import type { Conversation } from '@/types/chat'

/** The account select's first option: the project's account (no `claude_account`). */
export const ACCOUNT_DEFAULT = ':default'

export interface ConversationDetailsDraft {
  title: string
  /** A project id, or `none`. */
  projectId: string
  /**
   * `metadata.claude_account`: an account id, `"global"`, or
   * `ACCOUNT_DEFAULT` for the project's. Absent (the draft's start) leaves
   * it alone; the row reads `claudeAccountOf` until it is chosen.
   */
  claudeAccount?: string
  /**
   * `metadata.autocompact` (phase 3). Absent leaves it alone; `inherit`
   * removes the key.
   */
  autocompact?: AutocompactSetting
}

/** A conversation's `claude_account` as the select shows it. */
export function claudeAccountOf(
  metadata: Readonly<Record<string, unknown>> | undefined,
): string {
  const value = metadata?.claude_account
  return typeof value === 'string' && value.length > 0 ? value : ACCOUNT_DEFAULT
}

export interface DetailsPatch {
  title?: string
  set: Record<string, unknown>
  unset: string[]
}

/** The dialog's starting values for a conversation. */
export function detailsDraftOf(
  conversation: Pick<Conversation, 'title' | 'projectId'>,
): ConversationDetailsDraft {
  return {
    title: conversation.title,
    projectId: conversation.projectId ?? 'none',
  }
}

/**
 * The metadata write for a Save, or null when nothing but (maybe) the
 * project changed.
 */
export function buildDetailsPatch(
  conversation: Pick<Conversation, 'title' | 'sessionMetadata'>,
  draft: ConversationDetailsDraft,
): DetailsPatch | null {
  const patch: DetailsPatch = { set: {}, unset: [] }
  const title = draft.title.trim()
  if (title && title !== conversation.title) {
    patch.title = title
    patch.set.title_manual = true
  }
  if (
    draft.claudeAccount !== undefined &&
    draft.claudeAccount !== claudeAccountOf(conversation.sessionMetadata)
  ) {
    if (draft.claudeAccount === ACCOUNT_DEFAULT)
      patch.unset.push('claude_account')
    else patch.set.claude_account = draft.claudeAccount
  }
  if (
    draft.autocompact !== undefined &&
    !sameSetting(draft.autocompact, autocompactOf(conversation))
  ) {
    if (draft.autocompact.mode === 'inherit') patch.unset.push('autocompact')
    else patch.set.autocompact = draft.autocompact
  }
  return patch.title !== undefined ||
    Object.keys(patch.set).length > 0 ||
    patch.unset.length > 0
    ? patch
    : null
}

/** The patch applied to a metadata map (the `session::set-meta` fallback). */
export function applyPatchToMetadata(
  metadata: Readonly<Record<string, unknown>> | undefined,
  patch: Pick<DetailsPatch, 'set' | 'unset'>,
): Record<string, unknown> {
  const next: Record<string, unknown> = { ...(metadata ?? {}), ...patch.set }
  for (const key of patch.unset) delete next[key]
  return next
}
