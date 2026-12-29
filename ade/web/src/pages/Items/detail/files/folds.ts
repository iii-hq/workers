// From T3 Code (MIT), see ade/NOTICE.
import type { ChangedFile } from '../../types'
import { MANY_LINES } from './patch'

export interface Folds {
  /** "Fold all" or "Unfold all", until a file is folded by itself. */
  all: boolean | null
  own: ReadonlyMap<string, boolean>
}

export const NO_FOLDS: Folds = { all: null, own: new Map() }

export const isLong = ({ additions, deletions }: ChangedFile) =>
  (additions ?? 0) + (deletions ?? 0) > MANY_LINES

export function isFolded(
  folds: Folds,
  file: ChangedFile,
  viewed: boolean,
  /** As somebody has set it for every diff. */
  startsFolded = false,
): boolean {
  return (
    folds.own.get(file.path) ??
    folds.all ??
    (startsFolded || viewed || isLong(file))
  )
}

export function withFold(folds: Folds, path: string, folded: boolean): Folds {
  return { ...folds, own: new Map(folds.own).set(path, folded) }
}
