import { AnimatePresence, motion, useReducedMotion } from 'motion/react'
import { Button } from '@/components/shadcn/button'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { cn } from '@/lib/utils'
import { settingsEnter, settingsFade } from '../../components/motion'

export type SaveStatus =
  | { kind: 'idle' }
  | { kind: 'saving' }
  | { kind: 'saved'; savedAtMs: number }
  | { kind: 'error'; message: string }

interface SaveBarProps {
  dirty: boolean
  onSave: () => void
  onReset: () => void
  status: SaveStatus
  /**
   * Disables Save when the form has a structural issue the operator can
   * see (e.g. duplicate dictionary key, empty key). The bar still shows
   * so the operator can Reset out of the bad state without leaving the
   * page.
   */
  saveDisabled?: boolean
  /** The margins of the page it closes, where they are not the editor's. */
  className?: string
}

/**
 * Sticky bottom save bar. Renders only when dirty or while a save is
 * in flight / has just failed — operators never see a useless bar on a
 * freshly-loaded form. It rises 8px into place on the first edit and
 * fades out once the draft is clean again; under reduced motion only the
 * opacity runs.
 *
 * The bar is anchored inside the editor (not portalled to the page
 * shell) so it scrolls with the form on tall configurations. The
 * sticky-bottom positioning sits the bar just above the bottom edge of
 * the editor's scroll viewport.
 */
export function SaveBar({
  dirty,
  onSave,
  onReset,
  status,
  saveDisabled,
  className,
}: SaveBarProps) {
  const reduceMotion = useReducedMotion()
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const size = phone ? 'touch' : 'default'
  const inFlight = status.kind === 'saving'
  const shouldShow = dirty || inFlight || status.kind === 'error'
  const hidden = reduceMotion
    ? { opacity: 0 }
    : { opacity: 0, transform: 'translateY(8px)' }
  const shown = reduceMotion
    ? { opacity: 1 }
    : { opacity: 1, transform: 'translateY(0px)' }

  return (
    <AnimatePresence initial={false}>
      {shouldShow ? (
        <motion.div
          key="save-bar"
          initial={hidden}
          animate={{ ...shown, transition: settingsEnter }}
          exit={{ opacity: 0, transition: settingsFade }}
          className={cn(
            'sticky inset-x-0 bottom-0 flex min-h-12 shrink-0 items-center justify-between gap-4 border-t border-edge bg-bar px-5 py-2 @3xl:px-14',
            className,
          )}
        >
          <SaveStatusText status={status} dirty={dirty} />
          <div className="flex shrink-0 items-center gap-2">
            <Button
              type="button"
              variant="ghost"
              size={size}
              onClick={onReset}
              disabled={inFlight}
            >
              Reset
            </Button>
            <Button
              type="button"
              size={size}
              onClick={onSave}
              disabled={inFlight || saveDisabled || !dirty}
            >
              {inFlight ? 'Saving…' : 'Save changes'}
            </Button>
          </div>
        </motion.div>
      ) : null}
    </AnimatePresence>
  )
}

function SaveStatusText({
  status,
  dirty,
}: {
  status: SaveStatus
  dirty: boolean
}) {
  if (status.kind === 'error') {
    return (
      <p
        className="line-clamp-3 min-w-0 text-sm leading-5 wrap-anywhere text-destructive"
        role="alert"
      >
        Error: {status.message}
      </p>
    )
  }
  if (status.kind === 'saving') {
    return <p className="text-sm leading-5 text-muted-foreground">Saving…</p>
  }
  if (status.kind === 'saved' && !dirty) {
    return <p className="text-sm leading-5 text-muted-foreground">Saved</p>
  }
  if (dirty) {
    return (
      <p className="text-sm leading-5 text-muted-foreground">Unsaved changes</p>
    )
  }
  return null
}
