// What a screen tells the shell's tabs: the count a tab wears is known where its list is built, not in the frame.
import { createContext, useContext, useEffect } from 'react'

/** Counts by tab: Needs you on Home, Secrets & variables on an environment (`unapplied`: worker config changes not applied; `unsaved`: what the Secrets tab itself reports, filled by the frame, never by a screen). */
export type TabCounts = { needs?: number; secrets?: number; unapplied?: number; unsaved?: number }

export const ReportCounts = createContext<(scope: string, c: TabCounts) => void>(() => undefined)

/**
 * Say the counts of `scope`'s tabs (`''`: Home's; an environment id: that environment's) to the frame around the
 * page. They stay until said again.
 */
export function useReportCounts(scope: string, c: TabCounts) {
  const set = useContext(ReportCounts)
  useEffect(() => set(scope, c), [set, scope, c.needs, c.secrets, c.unapplied])
}
