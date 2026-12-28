// From T3 Code (MIT), see ade/NOTICE.
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import { Check, Copy } from '@iii-workers/icons'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { Hint } from '../list/hint'

/** A name in the font of code; a click copies it. */
export function CopyName({
  value,
  label,
  className,
}: {
  value: string
  label: string
  className?: string
}) {
  const { state, copy } = useCopyFlash(value)
  const copied = state === 'copied'
  const said = copied
    ? 'Copied'
    : state === 'failed'
      ? "It couldn't be copied"
      : null
  return (
    <Hint label={said ?? value} className={cn('min-w-0', className)}>
      <Pressable
        aria-label={said ?? `${label}: ${value}`}
        onClick={copy}
        className="group inline-flex min-w-0 items-center gap-1 rounded-sm px-1 py-0.5 font-code hover:bg-surface-hover hover:text-ink"
      >
        <span className="min-w-0 truncate">{value}</span>
        {copied ? (
          <Check aria-hidden className="size-4 shrink-0" />
        ) : (
          <Copy
            aria-hidden
            className="size-4 shrink-0 opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100"
          />
        )}
      </Pressable>
    </Hint>
  )
}
