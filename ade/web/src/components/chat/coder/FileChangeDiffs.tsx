import { ChevronRight } from '@iii-workers/icons'
import { type ReactNode, useId, useMemo, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { FileDiff } from '@/components/ui/FileDiff'
import { Pressable } from '@/components/ui/Pressable'
import { Skeleton } from '@/components/ui/Skeleton'
import { cn } from '@/lib/utils'
import { changeSize, type FileChange } from './file-changes'
import type { ChangeBody } from './use-change-bodies'

/**
 * The files a call changed, one under the other in a single column: lines
 * wrap, the numbers stay small, and only the code is under the thumb. One
 * file is its diff alone (the sheet's title names it); several fold.
 */
export function FileChangeDiffs({
  changes,
  bodies,
  fallback,
  onOpen,
  canOpen,
}: {
  changes: readonly FileChange[]
  bodies: readonly ChangeBody[]
  /** Opens one file of several in the IDE. */
  onOpen?: (change: FileChange) => void
  canOpen?: (change: FileChange) => boolean
  /** What the result itself says, when the exact change is not kept. */
  fallback?: ReactNode
}) {
  const alone = changes.length === 1
  const missing = bodies.some(
    (body, index) => body.state === 'gone' && !changes[index].error,
  )
  return (
    <div data-file-change-diffs="">
      {changes.map((change, index) => (
        <FileSection
          // The same path may be changed twice in one call.
          // biome-ignore lint/suspicious/noArrayIndexKey: a call's files never move
          key={`${change.path}:${index}`}
          change={change}
          body={bodies[index]}
          alone={alone}
          defaultOpen={index < 3}
          onOpen={
            onOpen && canOpen?.(change) ? () => onOpen(change) : undefined
          }
        />
      ))}
      {missing && fallback ? (
        <div data-file-change-fallback="">
          <p className="border-t border-edge px-4 py-3 text-body text-ink-faint">
            The exact change is no longer kept. This is what the call reported.
          </p>
          {fallback}
        </div>
      ) : null}
    </div>
  )
}

function FileSection({
  change,
  body,
  alone,
  defaultOpen,
  onOpen,
}: {
  change: FileChange
  body: ChangeBody
  alone: boolean
  defaultOpen: boolean
  onOpen?: () => void
}) {
  const [open, setOpen] = useState(alone || defaultOpen)
  const bodyId = useId()
  const parts = change.path.split('/').filter(Boolean)
  const name = parts.pop() ?? change.path
  const size = useMemo(
    () => (!alone && body.state === 'ready' ? changeSize(body.bodies) : null),
    [alone, body],
  )
  return (
    <section data-file-change={change.path}>
      {alone ? null : (
        <Pressable
          aria-expanded={open}
          aria-controls={bodyId}
          onClick={() => setOpen((value) => !value)}
          className="flex min-h-12 w-full items-center gap-2 border-b border-edge bg-popover px-4 py-2 text-left"
        >
          <span className="max-w-3/5 shrink-0 truncate font-geist-mono text-sm text-ink">
            {name}
          </span>
          <span className="min-w-0 flex-1 truncate font-geist-mono text-xs text-ink-faint">
            {parts.join('/')}
          </span>
          {size ? (
            <span className="flex shrink-0 gap-1.5 font-geist-mono text-body tabular-nums">
              {size.added > 0 ? (
                <span className="text-ok">+{size.added}</span>
              ) : null}
              {size.removed > 0 ? (
                <span className="text-alert">−{size.removed}</span>
              ) : null}
            </span>
          ) : change.error ? (
            <span className="shrink-0 text-body text-alert">Failed</span>
          ) : null}
          <ChevronRight
            aria-hidden
            className={cn(
              'size-4 shrink-0 text-ink-ghost transition-transform duration-(--motion-duration-control) motion-reduce:transition-none',
              open && 'rotate-90',
            )}
          />
        </Pressable>
      )}
      {open ? (
        <div id={bodyId}>
          {change.error ? (
            <p className="px-4 py-3 text-body break-words text-alert">
              {change.error}
            </p>
          ) : body.state === 'loading' ? (
            <div
              role="status"
              aria-label="Loading the change"
              className="flex flex-col gap-2 px-4 py-4"
            >
              <Skeleton className="h-3 w-2/3" />
              <Skeleton className="h-3 w-1/2" />
              <Skeleton className="h-3 w-5/6" />
            </div>
          ) : body.state === 'binary' ? (
            <p className="px-4 py-3 text-body text-ink-faint">
              A binary file: there are no lines to compare.
            </p>
          ) : body.state === 'ready' ? (
            <FileDiff
              oldFile={{ name: change.path, contents: body.bodies.before }}
              newFile={{ name: change.path, contents: body.bodies.after }}
              disableFileHeader
            />
          ) : null}
          {onOpen ? (
            <div className="border-b border-edge px-4 py-2">
              <Button variant="secondary" size="touch" onClick={onOpen}>
                Open in IDE
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
    </section>
  )
}
