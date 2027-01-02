import { useMentionView } from '@/lib/mentions/views'
import type { ThreadShell } from './threadRelationships'

/**
 * A chat's title as it is now, the way `ChatName` has it: what this tab holds
 * live, else read once and shared. `gone`: it was deleted.
 */
export function useThreadTitle(
  threadId: string,
  thread: ThreadShell | null,
): { title: string; gone: boolean } {
  const view = useMentionView('session', threadId, { readLive: false })
  const live = view.status === 'ready' ? view.view.label : undefined
  const last = view.status === 'missing' ? view.label : undefined
  return {
    // A deleted chat's last name is newer than the engine's last list.
    title: live || last || thread?.title || 'Chat',
    // Also while the engine's last list still has it.
    gone: view.status === 'missing',
  }
}
