import { useEffect, useEffectEvent, useRef } from 'react'
import { takeLaunchShortcut } from '@/lib/launch-shortcuts'
import { sharedInArrived } from '@/lib/shared-in'
import type { WorkspaceLayoutSource } from '@/lib/workspace-tabs'

/** A layout that could not be read is asked for again every 5 seconds. */
const WAIT_MS = 8_000

/**
 * Shows what the page was opened for, something shared into it or a shortcut
 * on the installed console's icon, once the layout is there. A phone that just
 * woke up may reach the engine a moment later: its layout gets 8 seconds, and
 * an engine that keeps none is then taken as it is. A layout that comes later
 * still replaces the tabs, so the chat is opened once more then.
 */
export function useOpenedFor(
  layoutSource: WorkspaceLayoutSource,
  show: { chat: () => void; newChat: () => void; search: () => void },
): void {
  const cameForChat = useRef(false)
  const open = useEffectEvent(() => {
    const shared = sharedInArrived()
    const shortcut = takeLaunchShortcut()
    if (shared || shortcut === 'new-chat') cameForChat.current = true
    if (cameForChat.current) show.chat()
    if (shortcut === 'new-chat') show.newChat()
    if (shortcut === 'search') show.search()
    if (layoutSource === 'server') cameForChat.current = false
  })
  useEffect(() => {
    if (layoutSource === 'pending') return
    if (layoutSource === 'server') return open()
    const timer = window.setTimeout(open, WAIT_MS)
    return () => window.clearTimeout(timer)
  }, [layoutSource])
}
