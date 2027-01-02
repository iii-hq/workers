import { formatDateTime } from '@iii-dev/console-ui/format'
import { ChevronDown, TriangleAlert } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import { type MadeClick, useClicks } from '../api/clicks'
import { ago } from '../detail/Ago'
import type { ItemKind } from '../types'
import type { OpenItem } from './address'

/** What the workers call their changes, behind what kind of item it is of. */
const WORDS: Record<string, string> = {
  approve: 'Approved',
  assignees: 'Assignees',
  auto_merge: 'Set to merge by itself',
  close: 'Closed',
  comment: 'Comment',
  delete_comment: 'Comment deleted',
  draft: 'Made a draft',
  edit: 'Title or text',
  edit_comment: 'Comment changed',
  labels: 'Labels',
  merge: 'Merged',
  milestone: 'Milestone',
  move: 'Moved',
  ready: 'Made ready',
  reopen: 'Opened again',
  reply: 'Answer',
  rerun: 'Checks run again',
  resolve: 'Thread resolved or opened',
  review: 'Review',
  reviewers: 'Reviewers',
  stop_auto_merge: 'No longer merges by itself',
  unapprove: 'Approval taken back',
  update_branch: 'Branch updated',
}
const wordOf = (does: string) => {
  const name = does.replace(/^(?:mr|pr|issue)_/, '')
  return WORDS[name] ?? name.replaceAll('_', ' ')
}
const BECAME = {
  done: '',
  failed: ' (may not have worked)',
  sent: ' (no answer yet)',
}

/** One of the other page is listed there. */
const isOf = ({ id }: MadeClick, kind: ItemKind) =>
  !id || id.startsWith(`${kind}:`)

/** What was changed from these pages, newest first. */
export function YouChanged({
  kind,
  visible,
  now,
  onSelect,
}: {
  kind: ItemKind
  visible: boolean
  now: number
  onSelect: (item: OpenItem) => void
}) {
  const [open, setOpen] = useState(false)
  const { data } = useClicks(visible)
  const clicks = (data?.clicks ?? []).filter((one) => isOf(one, kind))
  const held = data?.held ?? []
  const away = data?.away ?? []
  const [last] = clicks
  const textOf = ({ do: does, label, scope, became }: MadeClick) =>
    `${wordOf(does)}${label ? ` · ${label}` : ''}${scope ? ` in ${scope}` : ''}${BECAME[became]}`
  const place = ({ worker, at, do: does, id }: MadeClick) =>
    `${worker} ${at} ${does} ${id ?? ''}`
  return (
    <>
      {held.map(({ worker, until }) => (
        <p
          key={worker}
          role="status"
          className="flex items-start gap-2 rounded-md bg-warn-muted px-3 py-1.5 text-xs text-ink"
        >
          <TriangleAlert
            aria-hidden
            className="mt-0.25 size-4 shrink-0 text-warn"
          />
          <span className="min-w-0 flex-1 wrap-anywhere">
            Many changes were made from here in a short time. Until{' '}
            {formatDateTime(until)} {worker} makes none without your approval.
            Look below whether all of them are yours.
          </span>
        </p>
      ))}
      {away.length > 0 ? (
        <p role="status" className="px-3 text-xs text-ink-faint">
          What was changed through {away.join(' and ')} can’t be read just now.
        </p>
      ) : null}
      {last ? (
        <section
          aria-label="Changed from here"
          className="px-3 text-xs text-ink-faint"
        >
          <div className="flex items-center gap-2">
            <span className="min-w-0 flex-1 truncate">
              You changed: {textOf(last)}, {ago(last.at, now)}
            </span>
            <Button
              variant="quiet"
              size="xs"
              aria-expanded={open}
              onClick={() => setOpen(!open)}
            >
              {open ? 'Hide' : `All ${clicks.length}`}
              <ChevronDown aria-hidden className={cn(open && 'rotate-180')} />
            </Button>
          </div>
          {open ? (
            <ul className="mt-1 flex max-h-60 flex-col overflow-y-auto">
              {clicks.map((one) => {
                const { id, worker, at } = one
                const words = (
                  <>
                    <span className="min-w-0 flex-1 wrap-anywhere">
                      {textOf(one)}
                    </span>
                    <time dateTime={at} className="shrink-0 tabular-nums">
                      {ago(at, now)}
                    </time>
                  </>
                )
                return (
                  <li key={place(one)}>
                    {id ? (
                      <button
                        type="button"
                        className="flex w-full items-start gap-2 rounded-md px-2 py-1 text-left outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50"
                        onClick={() => onSelect({ worker, id })}
                      >
                        {words}
                      </button>
                    ) : (
                      <div className="flex items-start gap-2 px-2 py-1">
                        {words}
                      </div>
                    )}
                  </li>
                )
              })}
            </ul>
          ) : null}
        </section>
      ) : null}
    </>
  )
}
