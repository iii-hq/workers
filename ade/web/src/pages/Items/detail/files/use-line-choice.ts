import type { SelectedLineRange } from '@pierre/diffs'
import { type KeyboardEvent, useState } from 'react'
import type { CodeItem } from './code-context'
import { type DiffLine, linesOf, placeOf } from './lines'

export interface Choice {
  id: string
  range: SelectedLineRange
  /** The line it stands on, for a screen reader. */
  words: string
}

interface Chosen {
  item: CodeItem
  /** Where it began; Shift moves only the other end. */
  from: number
  at: number
}

function choiceOf({ item, from, at }: Chosen, lines: DiffLine[]): Choice {
  const start = placeOf(lines[from])
  const end = placeOf(lines[at])
  const { text, old, new: now } = lines[at]
  const what = old === undefined ? 'added' : now === undefined ? 'removed' : ''
  return {
    id: item.id,
    range: {
      start: start.line,
      side: start.side,
      end: end.line,
      endSide: end.side,
    },
    words: [`Line ${end.line}`, what, text.trim()].filter(Boolean).join(', '),
  }
}

/**
 * Lines chosen with the keyboard: the arrows move, Shift takes more of the
 * same part, Enter writes a comment, Escape ends it.
 */
export function useLineChoice({
  onMove,
  onDone,
}: {
  onMove: (choice: Choice) => void
  onDone: (choice: Choice) => void
}) {
  const [chosen, setChosen] = useState<Chosen | null>(null)
  const move = (next: Chosen, lines: DiffLine[]) => {
    setChosen(next)
    onMove(choiceOf(next, lines))
  }
  return {
    choice: chosen && choiceOf(chosen, linesOf(chosen.item.fileDiff)),
    begin: (item: CodeItem) => {
      const lines = linesOf(item.fileDiff)
      const at = Math.max(
        lines.findIndex(
          (line) => line.old === undefined || line.new === undefined,
        ),
        0,
      )
      if (lines[at]) move({ item, from: at, at }, lines)
    },
    end: () => setChosen(null),
    onKeyDown: (event: KeyboardEvent) => {
      if (!chosen) return
      const lines = linesOf(chosen.item.fileDiff)
      const step = { ArrowDown: 1, ArrowUp: -1 }[event.key]
      if (step) {
        const at = chosen.at + step
        const from = event.shiftKey ? chosen.from : at
        if (lines[at] && lines[at].hunk === lines[from].hunk)
          move({ ...chosen, from, at }, lines)
      } else if (event.key === 'Enter') {
        onDone(choiceOf(chosen, lines))
        setChosen(null)
      } else if (event.key === 'Escape') setChosen(null)
      else return
      event.preventDefault()
      event.stopPropagation()
    },
  }
}
