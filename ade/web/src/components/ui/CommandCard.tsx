import { Check, Copy } from '@iii-workers/icons'
import type * as React from 'react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { copyTextToClipboard } from '@/lib/clipboard'
import { cn } from '@/lib/utils'

type CopyState = 'idle' | 'copied' | 'failed'

interface CommandCardProps {
  /** The command, verbatim — shown after the `$` prompt and copied. */
  command: string
  /** Output lines under the command (e.g. a live install log). */
  children?: React.ReactNode
  className?: string
}

/**
 * A shell command to run elsewhere: the command in mono with its copy button
 * beside it, and any output streamed beneath.
 */
export function CommandCard({
  command,
  children,
  className,
}: CommandCardProps) {
  const [copyState, setCopyState] = useState<CopyState>('idle')
  const flashRef = useRef<number | null>(null)

  useEffect(
    () => () => {
      if (flashRef.current != null) window.clearTimeout(flashRef.current)
    },
    [],
  )

  // The shared helper, never the raw async clipboard API: that API is
  // undefined over `http://<LAN-IP>` (insecure context) and would no-op.
  const handleCopy = useCallback(() => {
    void copyTextToClipboard(command).then((ok) => {
      setCopyState(ok ? 'copied' : 'failed')
      if (flashRef.current != null) window.clearTimeout(flashRef.current)
      flashRef.current = window.setTimeout(
        () => {
          flashRef.current = null
          setCopyState('idle')
          // A failure stays long enough to read and act on.
        },
        ok ? 1200 : 4000,
      )
    })
  }, [command])

  return (
    <div
      data-keep-mono
      className={cn(
        'flex flex-col rounded-md border border-edge bg-card font-mono text-body leading-5',
        className,
      )}
    >
      <div className="flex min-h-11 items-center pl-3">
        <span className="min-w-0 flex-1 py-2.5 break-words text-ink">
          <span aria-hidden className="select-none text-ink-ghost">
            {'$ '}
          </span>
          {command}
        </span>
        <span role="status" className="sr-only">
          {copyState === 'copied'
            ? 'Command copied'
            : copyState === 'failed'
              ? "Couldn't copy the command"
              : ''}
        </span>
        <Tooltip>
          <TooltipTrigger
            render={
              <Button
                variant="quiet"
                size="icon-touch"
                aria-label="Copy command"
                onClick={handleCopy}
              >
                {copyState === 'copied' ? (
                  <Check className="text-ok" aria-hidden />
                ) : (
                  <Copy aria-hidden />
                )}
              </Button>
            }
          />
          <TooltipContent side="bottom">
            {copyState === 'copied'
              ? 'Copied'
              : copyState === 'failed'
                ? "Couldn't copy"
                : 'Copy command'}
          </TooltipContent>
        </Tooltip>
      </div>
      {/* A failed copy says so in the card, not only in a tooltip (which
          touch never shows), so the reader knows to select it by hand. */}
      {copyState === 'failed' ? (
        <span className="px-3 pb-2.5 font-inter text-ink-faint">
          Couldn't copy, select the command instead
        </span>
      ) : null}
      {children ? <div className="px-3 pb-2.5">{children}</div> : null}
    </div>
  )
}
