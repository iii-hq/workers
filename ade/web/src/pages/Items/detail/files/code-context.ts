import type { CodeViewDiffItem } from '@pierre/diffs'
import { createContext, use } from 'react'
import type { ChangedFile, ItemAnswer } from '../../types'
import type { Notes } from './threads'

/** A file in the viewer, with what its head shows. */
export interface CodeItem extends CodeViewDiffItem<Notes> {
  file: ChangedFile
  loading: boolean
}

/** What the parts drawn inside the viewer need. It draws them on its own. */
export interface Code {
  answer: ItemAnswer
  /** Folds or unfolds one file. */
  fold: (path: string, folded: boolean) => void
  /** Reads the patch of a file that was too big to come with the others. */
  load: (path: string) => void
  next: {
    more: boolean
    loading: boolean
    failed: string | null
    load: () => void
    /** How many files are there: after each part it looks again. */
    loaded: number
  }
}

export const CodeContext = createContext<Code | null>(null)

export function useCode(): Code {
  const code = use(CodeContext)
  if (!code) throw new Error('Outside of the code tab')
  return code
}
