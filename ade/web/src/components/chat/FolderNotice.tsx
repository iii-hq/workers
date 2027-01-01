import { CircleAlert, TriangleAlert } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

/** Why a folder was refused: what failed, which folder, and what was answered. */
export interface FolderProblem {
  title: string
  path?: string
  detail?: string
}

/** An engine's reason as a sentence: first letter up, a full stop at the end. */
export function asSentence(reason: string): string {
  const text = reason.trim()
  if (!text) return text
  const sentence = text[0].toUpperCase() + text.slice(1)
  return /[.!?…]$/.test(sentence) ? sentence : `${sentence}.`
}

/**
 * A folder that can't be used, said in the list it was chosen from. Amber
 * waits for another choice; red is a folder the engine could not read.
 */
export function FolderNotice({
  tone = 'attention',
  problem,
  action,
}: {
  tone?: 'attention' | 'alert'
  problem: FolderProblem
  action?: ReactNode
}) {
  const Icon = tone === 'attention' ? TriangleAlert : CircleAlert
  return (
    <div
      role="alert"
      className={cn(
        'flex min-w-0 items-start gap-3 rounded-xl border px-3.5 py-3 font-inter',
        tone === 'attention'
          ? 'border-attention-edge bg-attention-surface'
          : 'border-edge bg-alert-muted',
      )}
    >
      <Icon
        aria-hidden
        className={cn(
          'mt-0.5 size-4.5 shrink-0',
          tone === 'attention' ? 'text-attention' : 'text-alert',
        )}
      />
      <span className="flex min-w-0 flex-1 flex-col items-start gap-0.5 text-sm text-ink-faint [overflow-wrap:anywhere]">
        <span className="text-base leading-5 font-semibold text-ink pointer-fine:text-sm">
          {problem.title}
        </span>
        {problem.path ? (
          <span className="font-mono text-body">{problem.path}</span>
        ) : null}
        {problem.detail ? <span>{problem.detail}</span> : null}
        {action ? <span className="pt-2">{action}</span> : null}
      </span>
    </div>
  )
}
