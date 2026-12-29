import { useEffect, useEffectEvent } from 'react'
import type { WorkspaceLayoutSource } from '@/lib/workspace-tabs'

/** A layout that could not be read is asked for again every 5 seconds. */
const WAIT_MS = 8_000

/**
 * Runs `open`, which shows something the page was opened for, once the layout
 * is there. A phone that just woke up may reach the engine a moment later, and
 * its layout would replace what `open` did: it gets that long, and an engine
 * that keeps no layout is then taken as it is. It may run again when the
 * server's layout comes after all, so `open` takes its reason with it.
 */
export function useOnceLaidOut(
  layoutSource: WorkspaceLayoutSource,
  open: () => void,
): void {
  const onLaidOut = useEffectEvent(open)
  useEffect(() => {
    if (layoutSource === 'pending') return
    if (layoutSource === 'server') return onLaidOut()
    const timer = window.setTimeout(onLaidOut, WAIT_MS)
    return () => window.clearTimeout(timer)
  }, [layoutSource])
}
