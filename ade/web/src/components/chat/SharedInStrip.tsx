import { Share, X } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { attachToComposer, insertIntoComposer } from '@/lib/composer-insert'
import { errText } from '@/lib/errors'
import {
  discardSharedIn,
  dismissSharedInFailure,
  markSharedInAdded,
  type SharedIn,
  sharedInFiles,
  useSharedIn,
} from '@/lib/shared-in'

function sharedLabel({ text, files }: SharedIn): string {
  const names = files.map(({ name }) => name).join(', ')
  return [names, text.split('\n')[0]].filter(Boolean).join(' · ')
}

/**
 * What other apps shared into the console, above the message box. "Add" puts
 * it behind whatever is written there; nothing is sent.
 */
export function SharedInStrip({
  conversationId,
  composerId,
}: {
  conversationId: string
  composerId: string
}) {
  const { shares, failed } = useSharedIn()
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  if (shares.length === 0 && !failed) return null

  const add = async (share: SharedIn) => {
    setBusy(share.id)
    setError(null)
    try {
      // The files first: without one of them nothing goes into the draft.
      const files = await sharedInFiles(share)
      if (share.text) insertIntoComposer(share.text, { composerId })
      attachToComposer(files, composerId)
      markSharedInAdded(share.id, conversationId)
    } catch (reason) {
      setError(errText(reason))
    } finally {
      setBusy(null)
    }
  }

  return (
    <section
      className="composer-queue-layer font-inter"
      aria-label="shared with iii"
    >
      <div className="flex h-11 items-center gap-2 px-3 text-sm text-ink">
        <Share aria-hidden className="size-4 shrink-0 text-ink-faint" />
        Shared with iii
      </div>
      <ul className="flex flex-col border-t border-edge py-1">
        {shares.map((share) => {
          const label = sharedLabel(share)
          const added = share.addedTo === conversationId
          return (
            <li
              key={share.id}
              className="flex min-h-control-touch items-center gap-2 pr-1.5 pl-3"
            >
              <span className="min-w-0 flex-1 truncate text-sm text-ink">
                {label}
              </span>
              {added ? (
                <span className="shrink-0 text-xs text-ink-faint">
                  In your message
                </span>
              ) : (
                <Button
                  variant="secondary"
                  size="sm"
                  className="shrink-0 pointer-coarse:h-control-touch"
                  disabled={busy !== null}
                  aria-label={`Add to message: ${label}`}
                  onClick={() => void add(share)}
                >
                  Add
                </Button>
              )}
              <IconButton
                label={`Discard: ${label}`}
                tooltipSide="top"
                className="shrink-0 pointer-coarse:size-control-touch"
                onClick={() =>
                  void discardSharedIn(share.id).catch((reason: unknown) =>
                    setError(errText(reason)),
                  )
                }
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
              ? `Could not add it: ${error}`
              : 'Something you shared could not be kept. Share it again.'}
          </span>
          <IconButton
            label="Dismiss"
            tooltipSide="top"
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
