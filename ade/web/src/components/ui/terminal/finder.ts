import type { TerminalFindMatch } from './src/surface'

/** `newest`: a new query starts at the match nearest the prompt. */
export type TerminalFindStep = 'newest' | 'next' | 'previous'

export interface TerminalFindResult {
  /** Which match is shown, from 0; -1 for none. */
  index: number
  total: number
}

/** The parts of the engine's surface a search needs. */
interface FindSurface {
  findMatches(query: string): readonly TerminalFindMatch[]
  revealMatch(match: TerminalFindMatch, query: string): void
  getSelection(): string
  clearSelection(): void
  clearFindCache(): void
}

const isAtOrAfter = (match: TerminalFindMatch, other: TerminalFindMatch) =>
  match.row > other.row ||
  (match.row === other.row && match.index >= other.index)

/**
 * Steps through the matches of a query, as T3 Code's terminal does
 * (`ThreadTerminalDrawer.tsx`): every step searches again, because output since
 * the last one can have added or moved matches, and goes on from the match shown.
 */
export function createFinder(surface: FindSurface): {
  find: (query: string, step: TerminalFindStep) => TerminalFindResult
  end: () => void
} {
  let shown: TerminalFindMatch | null = null
  let marked = ''
  // Not what the person has marked since, to copy it.
  const unmark = () => {
    if (shown && surface.getSelection() === marked) surface.clearSelection()
    shown = null
  }
  return {
    find(query, step) {
      const matches = surface.findMatches(query)
      if (matches.length === 0) {
        unmark()
        return { index: -1, total: 0 }
      }
      let index = matches.length - 1
      const from = shown
      if (step !== 'newest' && from) {
        const found = matches.findIndex((match) => isAtOrAfter(match, from))
        const at = found < 0 ? matches.length : found
        const same =
          matches[at]?.row === from.row && matches[at]?.index === from.index
        const next = step === 'previous' ? at - 1 : same ? at + 1 : at
        index = (next + matches.length) % matches.length
      }
      shown = matches[index]
      surface.revealMatch(shown, query)
      marked = surface.getSelection()
      return { index, total: matches.length }
    },
    end() {
      surface.clearFindCache()
      // A match left selected would turn the next Ctrl+C into a copy.
      unmark()
    },
  }
}
