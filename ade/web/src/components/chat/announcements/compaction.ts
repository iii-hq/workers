import type { CompactionTrigger } from '@/lib/autocompact'
import { subscribeObserved } from '@/lib/observe-events'
import type { Message } from '@/types/chat'
import { cutText } from './cut-text'

interface CompactionEvent {
  session_id: string
  compaction_id: string
  phase: 'started' | 'completed'
  trigger: CompactionTrigger
  status?: 'ok' | 'busy' | 'empty' | 'failed' | 'cancelled'
  message?: string
}

function announcement(event: CompactionEvent): string | undefined {
  if (event.phase === 'started') return 'Compacting the conversation'
  if (event.phase !== 'completed') return
  switch (event.status) {
    case 'ok':
      return 'Compacted the conversation'
    case 'empty':
      return 'Nothing to compact'
    case 'busy':
      return 'Already compacting the conversation'
    case 'cancelled':
      return 'Compaction cancelled'
    case 'failed':
      return cutText(event.message ?? '', 300) || 'Compaction failed'
  }
}

/** A reload can miss the start event. The command and its notice survive it. */
export function compactCommand(messages: readonly Message[]): boolean {
  const last = messages.at(-1)
  if (last?.role === 'user') return last.command === true
  return last?.role === 'system' && last.compaction?.trigger === 'command'
}

export function observeCompactions(
  chat: string,
  say: (words: string, event: CompactionEvent, sawStart: boolean) => void,
) {
  let closed = false
  const seen = new Map<string, CompactionEvent['phase']>()
  const subscription = subscribeObserved<CompactionEvent>(
    'harness::on-compaction',
    { filters: { 'input.session_id': { $eq: chat } } },
    (event) => {
      if (closed || event?.session_id !== chat || !event.compaction_id) return
      if (event.trigger !== 'command' && event.trigger !== 'auto') return
      const previous = seen.get(event.compaction_id)
      if (previous === 'completed' || previous === event.phase) return
      const words = announcement(event)
      if (!words) return
      seen.set(event.compaction_id, event.phase)
      say(words, event, previous === 'started')
    },
  ).catch(() => undefined)
  return () => {
    closed = true
    void subscription.then((off) => off?.())
  }
}
