/* The squash message somebody writes in the branch and worktree menus: what
   stays when such a menu closes. */

import type { MergeOptions } from './use-worktree-ops'

export interface MergeDraft extends MergeOptions {
  path: string
  /** Somebody changed the message: it stays when the menu around it closes. */
  typed?: boolean
}

/** The draft a menu opens with again: the one somebody wrote in, or none. */
export const keptDraft = (draft: MergeDraft | null) => (draft?.typed ? draft : null)

/** The draft for a row's merge: the one already written there, or a fresh one. */
export const draftFor = (path: string) => (draft: MergeDraft | null) =>
  draft?.typed && draft.path === path ? draft : { path, squash: true, message: '' }
