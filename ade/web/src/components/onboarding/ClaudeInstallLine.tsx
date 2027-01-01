import { LoaderCircle } from '@iii-workers/icons'
import type { ClaudeInstallProgress } from '@/lib/onboarding/claude-install'
import { seconds, useNow } from './parts'

/** An install of Claude Code under way: what it is doing, and for how long. */
export function ClaudeInstallLine({
  progress,
}: {
  progress: ClaudeInstallProgress
}) {
  const now = useNow(true)
  return (
    <p className="flex items-start gap-2 font-sans text-body leading-5 text-muted-foreground">
      <LoaderCircle
        className="mt-0.5 size-4 shrink-0 animate-spin motion-reduce:animate-none"
        aria-hidden
      />
      <span className="min-w-0 text-pretty">
        {/* The seconds stay out of the status, or it would speak each one. */}
        <span role="status">{progress.line}</span>{' '}
        <span className="font-mono text-xs tabular-nums">
          ({seconds(now, progress.since)})
        </span>
      </span>
    </p>
  )
}

/** The end of what a failed install printed: the lines that say why. */
export function ClaudeInstallLog({ log }: { log: readonly string[] }) {
  const last = log.filter((line) => line.trim()).slice(-5)
  if (last.length === 0) return null
  return (
    <pre className="whitespace-pre-wrap break-words font-mono text-xs leading-5 text-muted-foreground">
      {last.join('\n')}
    </pre>
  )
}
