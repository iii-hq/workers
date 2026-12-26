import * as React from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from '@/components/shadcn/dialog'

// viewport: phone chrome — shared modal margins, stacked actions and touch targets.

export interface ConfirmDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The question, naming the thing at stake: `Delete index.html?`. */
  title: string
  /** One or two plain sentences: what happens, and whether it can be undone. */
  description?: React.ReactNode
  /** Choices that change what a yes does, under the description. */
  choices?: React.ReactNode
  confirmLabel?: string
  cancelLabel?: string
  /**
   * `danger` paints the confirm control in `destructive` for destructive
   * actions, and writes the question on it for whoever acts for a person.
   */
  tone?: 'default' | 'danger'
  /**
   * The confirmed action. A promise keeps the dialog open while it runs
   * (the confirm control shows `busyLabel`, nothing else is clickable) and
   * closes it once it resolves; a rejection stays open with its message
   * under the description, and the confirm control tries again.
   */
  onConfirm: () => void | Promise<void>
  onCancel?: () => void
  /** The confirm control's label while an async `onConfirm` runs. */
  busyLabel?: string
  /** Why the action failed, from outside the dialog (it opens on the failure,
 the confirm control then tries again). A rejected `onConfirm` sets its
 own. While one shows, the controls read `Retry …` and `Close`. */
  error?: string | null
  /**
   * Where focus goes when the dialog closes. `always` (the default) returns
   * it to the trigger; `cancel` returns it only on a cancel, so a confirmed
   * action can hand focus to what it reveals (a review region, a notice)
   * without the closing dialog taking it back after its exit animation.
   */
  returnFocus?: 'always' | 'cancel'
}

const AGENT_CONFIRM = 'data-agent-confirm'

/** What the confirm control does, in the words the dialog shows. */
function sentence(title: string, description: HTMLElement | null): string {
  // `innerText` keeps two paragraphs apart; jsdom has none.
  const shown = description?.innerText ?? description?.textContent ?? ''
  return `${title} ${shown}`.replace(/\s+/g, ' ').trim()
}

/**
 * The console's one confirmation, in place of `window.confirm`: the shadcn
 * dialog as an alert dialog, with a title, a short description, at most a
 * choice, and the actions on their own band. Nothing else goes in it. Cancel
 * owns initial focus; Escape, the close control, Cancel and a click outside
 * all cancel.
 */
export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  choices,
  confirmLabel = 'Continue',
  cancelLabel = 'Cancel',
  tone = 'default',
  onConfirm,
  onCancel,
  busyLabel,
  error: outsideError = null,
  returnFocus = 'always',
}: ConfirmDialogProps) {
  const cancelRef = React.useRef<HTMLButtonElement>(null)
  const descriptionRef = React.useRef<HTMLParagraphElement>(null)
  const confirmedRef = React.useRef(false)
  const [busy, setBusy] = React.useState(false)
  const [ownError, setError] = React.useState<string | null>(null)
  const error = ownError ?? outsideError
  const busyRef = React.useRef(false)
  // Each opening starts clean.
  React.useEffect(() => {
    if (!open) return
    confirmedRef.current = false
    setError(null)
  }, [open])
  const cancel = () => {
    if (busyRef.current) return
    onOpenChange(false)
    onCancel?.()
  }
  const confirm = () => {
    if (busyRef.current) return
    const result = onConfirm()
    if (!(result instanceof Promise)) {
      confirmedRef.current = true
      onOpenChange(false)
      return
    }
    busyRef.current = true
    setBusy(true)
    setError(null)
    result.then(
      () => {
        busyRef.current = false
        setBusy(false)
        confirmedRef.current = true
        onOpenChange(false)
      },
      (reason: unknown) => {
        busyRef.current = false
        setBusy(false)
        setError(reason instanceof Error ? reason.message : String(reason))
      },
    )
  }
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) cancel()
      }}
    >
      <DialogContent
        role="alertdialog"
        aria-busy={busy || undefined}
        className="flex max-h-[85dvh] w-[calc(100%-24px)] max-w-[440px] flex-col gap-0 overflow-hidden p-0 font-inter sm:max-w-[440px]"
        // Cancel takes the first focus: Enter never confirms by accident.
        initialFocus={() => cancelRef.current}
        finalFocus={() => returnFocus === 'always' || !confirmedRef.current}
      >
        {/* The text scrolls when it is taller than the dialog (at most 85vh), so
 the actions below always stay on screen. Its tab stop lets a
 keyboard scroll it (Safari focuses no scroll container itself). */}
        <section
          // biome-ignore lint/a11y/noNoninteractiveTabindex: the scrolling region must be reachable by keyboard
          tabIndex={0}
          className="min-h-0 overflow-y-auto overscroll-contain px-6 pt-6 pb-5 focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:ring-inset focus-visible:outline-none"
        >
          <DialogTitle className="break-words pr-8 text-base leading-6 font-semibold">
            {title}
          </DialogTitle>
          {description ? (
            <DialogDescription
              ref={descriptionRef}
              className="mt-1.5 break-words text-sm leading-[22px]"
            >
              {description}
            </DialogDescription>
          ) : null}
          {choices}
        </section>
        {/* Why the action failed stays in sight, above the actions, however
 far the text above is scrolled; on a very short screen it shrinks
 and scrolls before the actions do. */}
        {error ? (
          <p
            role="alert"
            // biome-ignore lint/a11y/noNoninteractiveTabindex: the error scrolls when long and must be reachable by keyboard
            tabIndex={0}
            className="max-h-[30dvh] min-h-0 overflow-y-auto px-6 pb-5 text-sm leading-[22px] break-words text-destructive focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:ring-inset focus-visible:outline-none"
          >
            {error}
          </p>
        ) : null}
        {/* The actions sit on their own band, one surface step down. */}
        <DialogFooter className="m-0 shrink-0 px-6 py-4">
          <Button
            ref={cancelRef}
            size="lg"
            type="button"
            variant="secondary"
            disabled={busy}
            onClick={cancel}
          >
            {error ? 'Close' : cancelLabel}
          </Button>
          <Button
            type="button"
            size="lg"
            variant={tone === 'danger' ? 'destructive' : 'default'}
            // Read off the dialog once it is drawn: a description can be any
            // element. Runs again on every render, so it follows a choice.
            ref={(control) => {
              if (tone !== 'danger') control?.removeAttribute(AGENT_CONFIRM)
              else
                control?.setAttribute(
                  AGENT_CONFIRM,
                  sentence(title, descriptionRef.current),
                )
            }}
            disabled={busy}
            onClick={confirm}
          >
            {busy && busyLabel
              ? busyLabel
              : error
                ? `Retry ${confirmLabel.charAt(0).toLowerCase()}${confirmLabel.slice(1)}`
                : confirmLabel}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

export interface ConfirmOptions
  extends Pick<
    ConfirmDialogProps,
    'title' | 'description' | 'confirmLabel' | 'cancelLabel' | 'tone'
  > {}

/**
 * `window.confirm` shaped around `ConfirmDialog`: render `dialog` once in the
 * component, then `await confirm({ title, … })` where the native box used to
 * be. Escape and Cancel resolve `false`; a second call while one is open
 * cancels the first; unmounting cancels whatever is open.
 */
export function useConfirm(): {
  confirm: (options: ConfirmOptions) => Promise<boolean>
  dialog: React.ReactNode
} {
  const [options, setOptions] = React.useState<ConfirmOptions | null>(null)
  const resolveRef = React.useRef<((confirmed: boolean) => void) | null>(null)
  const resolve = (confirmed: boolean) => {
    resolveRef.current?.(confirmed)
    resolveRef.current = null
  }
  const confirm = React.useCallback(
    (next: ConfirmOptions) =>
      new Promise<boolean>((resolvePromise) => {
        resolveRef.current?.(false)
        resolveRef.current = resolvePromise
        setOptions(next)
      }),
    [],
  )
  React.useEffect(() => () => resolveRef.current?.(false), [])
  // ConfirmDialog closes (onOpenChange) before it reports the outcome, so
  // only onConfirm/onCancel settle the promise.
  const dialog = (
    <ConfirmDialog
      open={options !== null}
      onOpenChange={(open) => {
        if (!open) setOptions(null)
      }}
      title={options?.title ?? ''}
      description={options?.description}
      confirmLabel={options?.confirmLabel}
      cancelLabel={options?.cancelLabel}
      tone={options?.tone}
      onConfirm={() => resolve(true)}
      onCancel={() => resolve(false)}
    />
  )
  return { confirm, dialog }
}
