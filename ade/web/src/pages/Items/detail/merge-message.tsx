import { ChevronRight } from '@iii-workers/icons'
import { useQuery } from '@tanstack/react-query'
import { useId, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import type { RepositoryChoice } from '@/hooks/use-repository-settings'
import { removeAgentCredits } from '@/lib/agent-credits'
import { cn } from '@/lib/utils'
import { callWorker, problemOf } from '../api/calls'
import type { ItemAnswer, MergeMessageAnswer } from '../types'
import { findAction } from './allowed-actions'

export interface MergeMessage {
  /** What goes along with the merge: only what isn't as the service has it. */
  input: Record<string, string>
  /** As they will be written. */
  shown: { name: string; value: string; isCleaned: boolean }[]
  /** Not known yet: nothing is merged before it can be seen. */
  isPending: boolean
  problem: string | null
}

/** After that the service writes its own, and the page says so. */
const PATIENCE_MS = 10_000

const NOTHING: MergeMessage = {
  input: {},
  shown: [],
  isPending: false,
  problem: null,
}

/** The message a merge will write, without the credits agents give themselves. */
export function useMergeMessage(
  worker: string,
  { item, can }: ItemAnswer,
  /** `null` while it isn't known. */
  method: string | null,
  { settings, isReading, isUnsure }: RepositoryChoice,
): MergeMessage {
  const merge = findAction(can, 'merge') ?? findAction(can, 'auto_merge')
  const head_sha = item.branch?.head_sha
  // A harness without these settings: then a merge is as it always was.
  const isAsked =
    !!merge?.message && !!head_sha && (isReading || isUnsure || !!settings)
  const { data, error, isPending } = useQuery({
    // Its title and its text can be part of it.
    queryKey: [
      'items',
      'merge-message',
      worker,
      item.id,
      head_sha,
      method,
      item.updated_at,
    ],
    queryFn: () =>
      callWorker<MergeMessageAnswer>(
        worker,
        'merge-message',
        { id: item.id, method, head_sha },
        PATIENCE_MS,
      ),
    enabled: isAsked && method !== null,
    staleTime: 60_000,
    retry: false,
  })
  if (!isAsked) return NOTHING
  if (error) return { ...NOTHING, problem: problemOf(error).message }
  if (isPending || isReading) return { ...NOTHING, isPending: true }
  // Not known in time: what is usual, and the person sees it.
  const removes = settings?.remove_agent_credits ?? true
  const messages = data.messages.map(({ field, name, value }) => {
    const cleaned = removes ? removeAgentCredits(value) : value
    // An empty one would bring the credits back.
    const written = cleaned === value || cleaned.trim() ? cleaned : item.title
    return { field, name, value: written, isCleaned: cleaned !== value }
  })
  return {
    ...NOTHING,
    input: Object.fromEntries(
      messages
        .filter(({ isCleaned }) => isCleaned)
        .map(({ field, value }) => [field, value]),
    ),
    shown: messages.filter(({ value }) => value.trim() !== ''),
  }
}

/** The message as it will be, before anybody merges. */
export function MergeMessageNote({
  message: { shown, problem },
  isForNow,
}: {
  message: MergeMessage
  /** It goes in by itself, with what was said then: this is for "Merge now". */
  isForNow: boolean
}) {
  const [open, setOpen] = useState(false)
  const id = useId()
  if (problem)
    return (
      <p
        dir="auto"
        className="px-4 pb-1 text-xs text-warn-strong wrap-anywhere"
      >
        The merge message couldn’t be read, so the service writes its own:{' '}
        {problem}
      </p>
    )
  if (shown.length === 0) return null
  const isCleaned = shown.some((one) => one.isCleaned)
  return (
    <div className="px-4 pb-1 text-xs text-ink-faint">
      <Pressable
        aria-expanded={open}
        aria-controls={id}
        className="inline-flex items-center gap-1 rounded-sm hover:text-ink"
        onClick={() => setOpen(!open)}
      >
        <ChevronRight
          aria-hidden
          className={cn(
            'size-4 shrink-0 transition-transform motion-reduce:transition-none',
            open && 'rotate-90',
          )}
        />
        {isForNow ? 'If you merge it now: ' : ''}
        {shown.map(({ name }) => name).join(', ')}
        {isCleaned ? ', without agent credits' : ''}
      </Pressable>
      <div id={id} hidden={!open} className="space-y-2 pt-1">
        {shown.map(({ name, value }) => (
          <section
            key={name}
            aria-label={name}
            // biome-ignore lint/a11y/noNoninteractiveTabindex: a long one scrolls
            tabIndex={0}
            className="max-h-48 overflow-auto rounded-md border border-border bg-paper-2 p-2"
          >
            <pre
              dir="auto"
              className="font-code whitespace-pre-wrap text-ink wrap-anywhere"
            >
              {value}
            </pre>
          </section>
        ))}
      </div>
    </div>
  )
}
