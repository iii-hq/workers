/* What a folder named in a chat opens as, once the worker has looked at it.
   React-free, so tests can import it without the page. */

import { stripDirSlash } from './paths'
import { relativeToRoot } from './turns'

export type FolderOpening =
  /** Unfold it in the tree; `showHidden` when a part of its path is a dotfolder. */
  | { open: 'tree'; rel: string; showHidden: boolean }
  /** Browse this folder instead of the current one. */
  | { open: 'root'; path: string }
  /** It is a file: a name without an extension can be one. */
  | { open: 'file' }
  | { open: 'nothing'; why: string }

/** What the worker said about a path: the folder it really is, or why not. */
export type FolderAnswer = { path: string } | { problem: string; code?: string }

/** The path is there and is no folder. The words alone would not do: a path
    below a file is "not a directory" too, and is nothing at all. */
const NOT_A_FOLDER = 'S212'
const NOT_THERE = 'S211'

export function folderOpening(
  answer: FolderAnswer,
  root: string | null,
  hiddenShown: boolean,
): FolderOpening {
  if ('problem' in answer) {
    if (answer.code === NOT_A_FOLDER) return { open: 'file' }
    const why = answer.code === NOT_THERE ? 'It is not there, or the IDE may not read it.' : answer.problem
    return { open: 'nothing', why }
  }
  const rel = root === null ? null : relativeToRoot(stripDirSlash(answer.path), root)
  if (rel === null) return { open: 'root', path: answer.path }
  const hidden = rel.split('/').some((part) => part.startsWith('.'))
  return { open: 'tree', rel, showHidden: hidden && !hiddenShown }
}
