import { createContext, useContext, useEffect, useRef } from 'react'
import type { EntryRef } from '../../../types'

/** What the masthead and the state notice can do for the open analysis. */
export interface DetailActions {
  busy: 'updating' | 'cancel' | 'reanalyze' | 'delete' | null
  cancel(): void
  reanalyze(): void
  remove(): void
  /** Absent when the console cannot open a conversation. */
  openSession?: () => void
  openInvestigation?: () => void
  viewSignals(): void
}

/** A chip was clicked: where its entry lives. `n` retriggers the same entry. */
export interface JumpTarget {
  entry: EntryRef
  n: number
}

// Dialogs are portals. They need the same fresh result as the detail.
export const CanChangeAnalysis = createContext(true)

export function useCanChangeAnalysis() {
  return useContext(CanChangeAnalysis)
}

// Let the menu return focus before opening a dialog, unless the pane was hidden.
export function useAfterMenuClose() {
  const timer = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  return (run: () => void) => () => {
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(run, 0)
  }
}
