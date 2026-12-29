import { useCallback, useEffect, useSyncExternalStore } from 'react'
import {
  isOpen,
  restoreScriptRuns,
  type ScriptRun,
  scriptRunsOf,
  subscribeScriptRuns,
} from '@/lib/script-runs'

/** The project scripts that run or ran for a chat, oldest first. */
export function useScriptRuns(chatId: string): readonly ScriptRun[] {
  const read = useCallback(() => scriptRunsOf(chatId), [chatId])
  return useSyncExternalStore(subscribeScriptRuns, read, read)
}

/** The same, with the ones from before this page. */
export function useRestoredScriptRuns(chatId: string): readonly ScriptRun[] {
  useEffect(() => void restoreScriptRuns(chatId), [chatId])
  return useScriptRuns(chatId)
}

/** The chat's first message waits for a script: nothing overtakes it. */
export function useScriptHolds(chatId: string): boolean {
  return useScriptRuns(chatId).some((run) => run.holds === true && isOpen(run))
}
