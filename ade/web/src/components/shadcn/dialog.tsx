import { Dialog as DialogPrimitive } from '@base-ui/react/dialog'
import { XIcon } from '@iii-workers/icons'
import type * as React from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { NEUTRAL_SURFACE } from '@/lib/neutral-surface'
import { PortalScope } from '@/lib/ui-scope'
import { cn } from '@/lib/utils'

function Dialog({ ...props }: DialogPrimitive.Root.Props) {
  return <DialogPrimitive.Root data-slot="dialog" {...props} />
}

function DialogTrigger({ ...props }: DialogPrimitive.Trigger.Props) {
  return <DialogPrimitive.Trigger data-slot="dialog-trigger" {...props} />
}

function DialogPortal({ ...props }: DialogPrimitive.Portal.Props) {
  return <DialogPrimitive.Portal data-slot="dialog-portal" {...props} />
}

function DialogClose({ ...props }: DialogPrimitive.Close.Props) {
  return <DialogPrimitive.Close data-slot="dialog-close" {...props} />
}

function DialogOverlay({
  className,
  ...props
}: DialogPrimitive.Backdrop.Props) {
  return (
    <DialogPrimitive.Backdrop
      data-slot="dialog-overlay"
      className={cn(
        'fixed inset-0 isolate z-50 bg-scrim duration-100 data-open:animate-in data-open:fade-in-0 data-closed:animate-out data-closed:fade-out-0',
        className,
      )}
      {...props}
    />
  )
}

/* Centred by `inset-0` + auto margins, never by a -50% translate: a
   translate on an odd width or height lands the box on a half pixel and
   the browser blurs every line of text in it.

   The sheet is a one-column grid. The column is `minmax(0, 1fr)`, not the
   implicit `auto`: an `auto` track grows to its content's min-content width
   (grid items default to `min-width: auto`), so one nowrap value or a table
   inside a worker's card widened the whole card past the sheet's max-width
   and it rendered clipped — nothing inside could truncate because nothing
   inside was ever narrower than its content. Pinned by dialog.test.tsx.

   `--dialog-max-width` lets a caller widen the desktop dialog without a
   viewport utility of its own (the console ratchets those). */
/** `palette`: the command palette's sheet — full screen on a phone, a wide
 *  card 12vh from the top on a pointer, no padding (its field and list run
 *  edge to edge). */
const DIALOG_VARIANT = {
  default: '',
  palette:
    'flex h-full max-h-none max-w-none min-w-0 flex-col gap-0 overflow-hidden rounded-none p-0 tracking-[-0.006em] antialiased ring-0 sm:mt-[12vh] sm:mb-auto sm:h-[min(32rem,76vh)] sm:w-[min(42rem,92vw)] sm:max-w-none sm:rounded-xl sm:ring-1',
  /** `page`: a page of the palette, as T3 Code has it: as high as what is in it,
   *  narrower, and a quarter of the way down where there is room. */
  page: 'flex h-full max-h-none max-w-none min-w-0 flex-col gap-0 overflow-hidden rounded-none p-0 tracking-[-0.006em] antialiased ring-0 sm:mt-[max(min(25vh,calc(90vh-26.25rem)),10vh)] sm:mb-auto sm:h-fit sm:max-h-[26.25rem] sm:w-[min(36rem,92vw)] sm:max-w-none sm:rounded-2xl sm:ring-1',
  /** `screen`: the whole screen at every width, growing down from the top,
   *  so a height set for a phone's keyboard keeps it at the top. */
  screen:
    'm-0 flex h-full max-h-none max-w-none min-w-0 flex-col overflow-hidden rounded-none sm:max-w-none',
} as const

function DialogContent({
  className,
  children,
  showCloseButton = true,
  variant = 'default',
  ...props
}: DialogPrimitive.Popup.Props & {
  showCloseButton?: boolean
  variant?: keyof typeof DIALOG_VARIANT
}) {
  return (
    <DialogPortal>
      {/* A worker's dialog stays under its `[data-iii-ui]` CSS scope. */}
      <PortalScope>
        <DialogOverlay />
        <DialogPrimitive.Popup
          data-slot="dialog-content"
          className={cn(
            NEUTRAL_SURFACE,
            'fixed inset-0 z-50 m-auto grid h-fit w-full max-w-[calc(100%-2rem)] grid-cols-[minmax(0,1fr)] gap-4 rounded-xl bg-dialog-surface p-4 font-inter text-sm text-popover-foreground ring-1 ring-dialog-edge shadow-floating duration-100 outline-none sm:max-w-[var(--dialog-max-width,24rem)] data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95',
            DIALOG_VARIANT[variant],
            className,
          )}
          {...props}
        >
          {children}
          {showCloseButton && (
            <Tooltip>
              <TooltipTrigger
                render={
                  <DialogPrimitive.Close
                    data-slot="dialog-close"
                    render={
                      <Button
                        variant="ghost"
                        className="absolute top-2 right-2 text-muted-foreground hover:text-foreground"
                        size="icon-sm"
                      />
                    }
                  />
                }
              >
                <XIcon />
                <span className="sr-only">Close</span>
              </TooltipTrigger>
              <TooltipContent side="bottom">Close</TooltipContent>
            </Tooltip>
          )}
        </DialogPrimitive.Popup>
      </PortalScope>
    </DialogPortal>
  )
}

function DialogHeader({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="dialog-header"
      className={cn('flex flex-col gap-2', className)}
      {...props}
    />
  )
}

function DialogFooter({
  className,
  showCloseButton = false,
  children,
  ...props
}: React.ComponentProps<'div'> & {
  showCloseButton?: boolean
}) {
  return (
    <div
      data-slot="dialog-footer"
      className={cn(
        '-mx-4 -mb-4 flex flex-col-reverse gap-2 rounded-b-xl border-t p-4 sm:flex-row sm:justify-end',
        className,
      )}
      {...props}
    >
      {children}
      {showCloseButton && (
        <DialogPrimitive.Close render={<Button variant="outline" />}>
          Close
        </DialogPrimitive.Close>
      )}
    </div>
  )
}

function DialogTitle({ className, ...props }: DialogPrimitive.Title.Props) {
  return (
    <DialogPrimitive.Title
      data-slot="dialog-title"
      className={cn('text-base leading-none font-medium', className)}
      {...props}
    />
  )
}

function DialogDescription({
  className,
  ...props
}: DialogPrimitive.Description.Props) {
  return (
    <DialogPrimitive.Description
      data-slot="dialog-description"
      className={cn(
        'text-sm text-muted-foreground *:[a]:underline *:[a]:underline-offset-3 *:[a]:hover:text-foreground',
        className,
      )}
      {...props}
    />
  )
}

export {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogOverlay,
  DialogPortal,
  DialogTitle,
  DialogTrigger,
}
