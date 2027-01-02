import { Share, X } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import {
  attachmentsFromFiles,
  splitOversized,
} from '@/lib/attachments/from-files'
import {
  attachToComposer,
  insertIntoComposer,
  requestComposerFocus,
} from '@/lib/composer-insert'
import { errText } from '@/lib/errors'
import {
  discardAllSharedIn,
  discardSharedIn,
  dismissSharedInFailure,
  markSharedInAdded,
  type SharedIn,
  sharedInFiles,
  useSharedIn,
} from '@/lib/shared-in'

/** Longer than any row, short enough for a label that is read out. */
const LABEL_LENGTH = 160

function sharedLabel({ text, files }: SharedIn): string {
  const names = files.map(({ name }) => name).join(', ')
  return [names, text.slice(0, LABEL_LENGTH).split('\n')[0]]
    .filter(Boolean)
    .join(' · ')
    .slice(0, LABEL_LENGTH)
}

/**
 * What other apps shared into the console, above the message box. "Add" puts
 * it behind whatever is written there; nothing is sent. Without `composerId`,
 * in a chat nobody can write in, it says where to go instead.
 */
export function SharedInStrip({ composerId }: { composerId?: string }) {
  const { shares, failed } = useSharedIn()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  // The message box this list stands above; another chat's is not it.
  const box = useRef<string | undefined>(undefined)
  useEffect(() => {
    box.current = composerId
    return () => {
      box.current = undefined
    }
  }, [composerId])
  if (shares.length === 0 && !failed && !error) return null

  const run = async (work: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await work()
    } catch (reason) {
      setError(errText(reason))
    } finally {
      setBusy(false)
    }
  }
  const add = (share: SharedIn) =>
    run(async () => {
      // The files first: without one of them nothing goes into the message.
      const files = await sharedInFiles(share)
      const { notice } = splitOversized(files)
      if (notice) throw new Error(notice)
      const attachments = await attachmentsFromFiles(files)
      if (!composerId || box.current !== composerId) return
      // Together, so a message sent now has all of it or nothing.
      if (share.text) insertIntoComposer(share.text, { composerId })
      attachToComposer(attachments, composerId)
      requestComposerFocus(composerId)
      await markSharedInAdded(share.id)
    })
  const discard = (share: SharedIn) =>
    run(async () => {
      await discardSharedIn(share.id)
      if (composerId) requestComposerFocus(composerId)
    })

  return (
    <section
      className="composer-queue-layer font-inter"
      aria-label="shared with iii"
    >
      <div className="flex h-11 items-center gap-2 px-3 text-sm text-ink">
        <Share aria-hidden className="size-4 shrink-0 text-ink-faint" />
        <span className="min-w-0 truncate">
          {composerId
            ? 'Shared with iii'
            : 'Shared with iii. Open another chat to add it.'}
        </span>
        {shares.length > 1 ? (
          <Button
            variant="quiet"
            size="sm"
            className="ml-auto shrink-0 pointer-coarse:h-control-touch"
            disabled={busy}
            onClick={() => void run(discardAllSharedIn)}
          >
            Discard all
          </Button>
        ) : null}
      </div>
      <ul className="flex max-h-36 flex-col overflow-y-auto overscroll-contain border-t border-edge py-1">
        {shares.map((share) => {
          const label = sharedLabel(share)
          const added = share.addedAt !== undefined
          return (
            <li
              key={share.id}
              className="flex min-h-control-touch shrink-0 items-center gap-2 pr-1.5 pl-3"
            >
              <span className="min-w-0 flex-1 truncate text-sm text-ink">
                {label}
              </span>
              <span role="status" className="shrink-0 text-xs text-ink-faint">
                {added ? 'Added' : null}
              </span>
              {composerId ? (
                <Button
                  variant={added ? 'quiet' : 'secondary'}
                  size="sm"
                  className="shrink-0 pointer-coarse:h-control-touch"
                  disabled={busy}
                  aria-label={`${added ? 'Add again' : 'Add to message'}: ${label}`}
                  onClick={() => void add(share)}
                >
                  {added ? 'Add again' : 'Add'}
                </Button>
              ) : null}
              <IconButton
                label={`Discard: ${label}`}
                tooltipSide="top"
                className="shrink-0 pointer-coarse:size-control-touch"
                disabled={busy}
                onClick={() => void discard(share)}
              >
                <X aria-hidden className="size-4" />
              </IconButton>
            </li>
          )
        })}
      </ul>
      {failed || error ? (
        <div
          role="alert"
          className="flex items-center gap-2 pr-1.5 pb-1 pl-3 text-xs text-destructive"
        >
          <span className="min-w-0 flex-1">
            {error
              ? `That did not work: ${error}`
              : 'Something you shared could not be kept. Make room here, or share less at once, and share it again.'}
          </span>
          <IconButton
            label="Dismiss"
            tooltipSide="top"
            className="shrink-0 pointer-coarse:size-control-touch"
            onClick={() => {
              setError(null)
              dismissSharedInFailure()
            }}
          >
            <X aria-hidden className="size-4" />
          </IconButton>
        </div>
      ) : null}
    </section>
  )
}
