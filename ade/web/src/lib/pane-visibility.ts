import { createContext, useContext } from 'react'

/** Whether the pane around is in front; a page behind another tab stays mounted. */
export const PaneVisibleContext = createContext(true)

export function usePaneVisible(): boolean {
  return useContext(PaneVisibleContext)
}
