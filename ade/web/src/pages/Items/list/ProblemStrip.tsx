import { ChevronDown, TriangleAlert } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import type { ProblemLine } from './words'

/** From three on they are one line, until somebody opens it. */
const MOST = 2

/** What couldn't be read, above the list for as long as it is so. */
export function ProblemStrip({ lines }: { lines: readonly ProblemLine[] }) {
  const [open, setOpen] = useState(false)
  if (lines.length === 0) return null
  const folds = lines.length > MOST
  return (
    <div
      role="status"
      aria-label="Could not be read"
      className="flex flex-col gap-1 rounded-md bg-warn-muted px-3 py-1.5 text-xs text-ink"
    >
      {folds ? (
        <div className="flex items-center gap-2">
          <TriangleAlert aria-hidden className="size-4 shrink-0 text-warn" />
          <span className="min-w-0 flex-1">{lines.length} problems</span>
          <Button
            variant="quiet"
            size="xs"
            aria-expanded={open}
            onClick={() => setOpen(!open)}
          >
            {open ? 'Hide' : 'Show'}
            <ChevronDown aria-hidden className={cn(open && 'rotate-180')} />
          </Button>
        </div>
      ) : null}
      {!folds || open ? (
        <ul className="flex flex-col gap-1">
          {lines.map(({ key, where, text, signInUrl }) => (
            <li key={key} className="flex items-start gap-2">
              {folds ? null : (
                <TriangleAlert
                  aria-hidden
                  className="mt-0.25 size-4 shrink-0 text-warn"
                />
              )}
              <span className="min-w-0 flex-1 wrap-anywhere">
                <span className="text-ink-faint">{where.join(' · ')}: </span>
                {text}
                {signInUrl ? (
                  <>
                    {' '}
                    <a
                      href={signInUrl}
                      target="_blank"
                      rel="noreferrer"
                      className="font-medium text-accent-ink underline-offset-4 hover:underline"
                    >
                      Sign in
                    </a>
                  </>
                ) : null}
              </span>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  )
}
