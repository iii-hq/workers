import { useLayoutEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import type { FiledHere } from './use-filed-here'

/** At the top of Archived: chats that are archived only in this browser. */
export function FiledHereLine({
  filed,
  onGone,
}: {
  filed: FiledHere
  /** It went while the keyboard was in it. */
  onGone: () => void
}) {
  const { count, movable, moving, putAway, archiveEverywhere } = filed
  const [asking, setAsking] = useState(false)
  const lineRef = useRef<HTMLDivElement>(null)
  const goneRef = useRef(onGone)
  goneRef.current = onGone
  useLayoutEffect(() => {
    const line = lineRef.current
    return () => {
      if (line?.contains(document.activeElement)) goneRef.current()
    }
  }, [])
  const staying = count - movable
  const all = movable === 1 ? '1 chat' : `${movable} chats`
  return (
    <div
      ref={lineRef}
      className="flex flex-col gap-1 px-2.5 py-1.5 text-xs text-ink-faint"
    >
      <p aria-live="polite">
        {count === 1
          ? '1 chat is archived only in this browser.'
          : `${count} chats are archived only in this browser.`}
      </p>
      <div className="-ml-2.5 flex flex-wrap">
        <Button
          variant="quiet"
          size="sm"
          aria-disabled={moving || movable === 0}
          onClick={() => {
            if (!moving && movable > 0) setAsking(true)
          }}
        >
          {moving ? 'Archiving…' : 'Archive everywhere'}
        </Button>
        {moving ? null : (
          <Button variant="quiet" size="sm" onClick={putAway}>
            Not now
          </Button>
        )}
      </div>
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title={`Archive ${all} everywhere?`}
        description={
          <>
            {movable === 1 ? 'It leaves' : 'They leave'} the chat list on all
            your devices.
            {staying > 0
              ? ` ${staying === 1 ? '1 chat works or waits for you and stays' : `${staying} chats work or wait for you and stay`} as ${staying === 1 ? 'it is' : 'they are'}.`
              : null}
          </>
        }
        confirmLabel={`Archive ${all}`}
        // The dialog doesn't wait for them: the line counts down.
        onConfirm={() => {
          void archiveEverywhere()
        }}
      />
    </div>
  )
}
