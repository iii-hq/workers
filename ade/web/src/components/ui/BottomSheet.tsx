import { Dialog as DialogPrimitive } from '@base-ui/react/dialog'
import { X } from '@iii-workers/icons'
import * as React from 'react'
import {
  Sheet,
  SheetClose,
  SheetDescription,
  SheetOverlay,
  SheetPortal,
  SheetTitle,
  SheetTrigger,
} from '@/components/shadcn/sheet'
import { PortalScope } from '@/lib/ui-scope'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

/** The sheet root (the shadcn sheet): the first API's one-argument `onOpenChange`. */
export function BottomSheet({
  onOpenChange,
  ...props
}: Omit<React.ComponentProps<typeof Sheet>, 'onOpenChange'> & {
  onOpenChange?: (open: boolean) => void
}) {
  return <Sheet {...props} onOpenChange={(open) => onOpenChange?.(open)} />
}
/**
 * The public API (`packages/console-ui/index.d.ts`) types the trigger and
 * close with `DialogTriggerProps`, Radix-shaped: `asChild` makes the single
 * child the control. Base UI spells that `render`; passing `asChild` through
 * would wrap the child button in a second one and leak an unknown DOM prop.
 */
type BottomSheetControlProps<P> = P & {
  /** Radix: the single child element is the control (Base UI `render`). */
  asChild?: boolean
  children?: React.ReactNode
}

export function BottomSheetTrigger({
  asChild,
  children,
  ...props
}: BottomSheetControlProps<React.ComponentProps<typeof SheetTrigger>>) {
  if (asChild && React.isValidElement(children)) {
    return (
      <SheetTrigger
        {...props}
        render={children as React.ReactElement<Record<string, unknown>>}
      />
    )
  }
  return <SheetTrigger {...props}>{children}</SheetTrigger>
}

export function BottomSheetClose({
  asChild,
  children,
  ...props
}: BottomSheetControlProps<React.ComponentProps<typeof SheetClose>>) {
  if (asChild && React.isValidElement(children)) {
    return (
      <SheetClose
        {...props}
        render={children as React.ReactElement<Record<string, unknown>>}
      />
    )
  }
  return <SheetClose {...props}>{children}</SheetClose>
}

interface BottomSheetPageNavigationValue {
  activePageId: string | null
  renderedPageId: string | null
  pageHost: HTMLDivElement | null
  openPage: (id: string, labelledBy: string, describedBy?: string) => void
  closePage: (id: string) => void
}

const BottomSheetPageNavigationContext =
  React.createContext<BottomSheetPageNavigationValue | null>(null)

/**
 * Lets adaptive controls replace the current sheet content with an in-sheet
 * detail page instead of stacking a second dialog and overlay on top.
 */
export function useBottomSheetPageNavigation() {
  return React.useContext(BottomSheetPageNavigationContext)
}

interface BottomSheetContentProps
  extends Omit<DialogPrimitive.Popup.Props, 'initialFocus' | 'finalFocus'> {
  /** Optional visible heading for simple, single-page sheets. */
  heading?: React.ReactNode
  description?: React.ReactNode
  closeLabel?: string
  headerClassName?: string
  overlayClassName?: string
}

/** Viewport-bounded mobile dialog with in-sheet page navigation and focus recovery. */
export const BottomSheetContent = React.forwardRef<
  HTMLDivElement,
  BottomSheetContentProps
>(
  (
    {
      className,
      children,
      heading,
      description,
      closeLabel = 'Close',
      headerClassName,
      overlayClassName,
      'aria-labelledby': ariaLabelledBy,
      'aria-describedby': ariaDescribedBy,
      ...props
    },
    ref,
  ) => {
    const closeButtonRef = React.useRef<HTMLButtonElement>(null)
    const returnFocusRef = React.useRef<HTMLElement | null>(null)
    const pageActivationFrameRef = React.useRef<number | null>(null)
    const [activePageId, setActivePageId] = React.useState<string | null>(null)
    const [renderedPageId, setRenderedPageId] = React.useState<string | null>(
      null,
    )
    const [pageLabelledBy, setPageLabelledBy] = React.useState<string | null>(
      null,
    )
    const [pageDescribedBy, setPageDescribedBy] = React.useState<string | null>(
      null,
    )
    const [pageHost, setPageHost] = React.useState<HTMLDivElement | null>(null)
    const cancelPageActivation = React.useCallback(() => {
      if (
        pageActivationFrameRef.current !== null &&
        typeof window !== 'undefined'
      ) {
        window.cancelAnimationFrame(pageActivationFrameRef.current)
      }
      pageActivationFrameRef.current = null
    }, [])
    const openPage = React.useCallback(
      (id: string, labelledBy: string, describedBy?: string) => {
        cancelPageActivation()
        setRenderedPageId(id)
        setPageLabelledBy(labelledBy)
        setPageDescribedBy(describedBy ?? null)

        /* Page side-by-side needs the incoming page to reach its inactive
 offset for one paint before data-active flips. Mounting and
 activating in the same commit skips the transition entirely. */
        setActivePageId(null)
        if (
          typeof window === 'undefined' ||
          typeof window.requestAnimationFrame !== 'function' ||
          (typeof window.matchMedia === 'function' &&
            window.matchMedia('(prefers-reduced-motion: reduce)').matches)
        ) {
          setActivePageId(id)
          return
        }
        pageActivationFrameRef.current = window.requestAnimationFrame(() => {
          pageActivationFrameRef.current = window.requestAnimationFrame(() => {
            pageActivationFrameRef.current = null
            setActivePageId(id)
          })
        })
      },
      [cancelPageActivation],
    )
    const closePage = React.useCallback(
      (id: string) => {
        cancelPageActivation()
        setActivePageId((current) => (current === id ? null : current))
      },
      [cancelPageActivation],
    )
    React.useEffect(
      () => () => {
        cancelPageActivation()
      },
      [cancelPageActivation],
    )
    const pageNavigation = React.useMemo(
      () => ({
        activePageId,
        renderedPageId,
        pageHost,
        openPage,
        closePage,
      }),
      [activePageId, renderedPageId, pageHost, openPage, closePage],
    )
    const pageAria =
      activePageId !== null
        ? {
            'aria-labelledby': pageLabelledBy ?? undefined,
            'aria-describedby': pageDescribedBy ?? undefined,
          }
        : {
            ...(ariaLabelledBy !== undefined
              ? { 'aria-labelledby': ariaLabelledBy }
              : {}),
            ...(ariaDescribedBy !== undefined
              ? { 'aria-describedby': ariaDescribedBy }
              : {}),
          }

    return (
      <SheetPortal>
        <PortalScope>
          <SheetOverlay
            className={cn(
              'iii-ui-motion-sheet-overlay z-40 bg-scrim md:hidden',
              overlayClassName,
            )}
          />
          <DialogPrimitive.Popup
            ref={ref}
            className={cn(
              'iii-ui-motion-sheet fixed inset-x-0 bottom-0 z-50 mx-auto flex max-h-[calc(100dvh-1.5rem)] max-w-140 flex-col overflow-hidden overscroll-contain md:hidden',
              'rounded-t-xl border-t border-edge bg-popover font-inter text-ink shadow-floating',
              'pb-[max(0.75rem,env(safe-area-inset-bottom))] focus:outline-none',
              className,
            )}
            // Opened from a keyboard, the close button takes the first focus
            // (never a row deep in a long list); under a finger the sheet
            // itself does, so no control opens with a ring around it.
            // Whatever opened the sheet gets focus back.
            initialFocus={(openedBy) => {
              returnFocusRef.current =
                document.activeElement instanceof HTMLElement
                  ? document.activeElement
                  : null
              const close = closeButtonRef.current
              return openedBy === 'touch' || openedBy === 'pen'
                ? (close?.closest<HTMLElement>('[role="dialog"]') ?? close)
                : close
            }}
            finalFocus={() => returnFocusRef.current}
            {...pageAria}
            {...props}
          >
            <div
              className="flex h-4 shrink-0 items-center justify-center pt-1"
              aria-hidden
            >
              <span className="h-1 w-9 rounded-full bg-input" />
            </div>

            <BottomSheetPageNavigationContext.Provider value={pageNavigation}>
              <div className="relative flex min-h-0 min-w-0 flex-1 overflow-hidden">
                <div
                  data-active={activePageId === null}
                  aria-hidden={activePageId !== null}
                  inert={activePageId !== null}
                  className="iii-ui-motion-picker-page relative flex min-h-0 min-w-0 flex-1 flex-col [--picker-page-offset:calc(var(--distance-base)*-1)]"
                >
                  {heading ? (
                    <div
                      className={cn(
                        'shrink-0 px-4 pt-1.5 pb-3 pr-14',
                        headerClassName,
                      )}
                    >
                      <BottomSheetTitle>{heading}</BottomSheetTitle>
                      {description ? (
                        <BottomSheetDescription>
                          {description}
                        </BottomSheetDescription>
                      ) : null}
                    </div>
                  ) : null}
                  {children}
                </div>

                <div
                  ref={setPageHost}
                  data-active={activePageId !== null}
                  aria-hidden={activePageId === null}
                  inert={activePageId === null}
                  className="iii-ui-motion-picker-page absolute inset-0 flex min-h-0 min-w-0 flex-col [--picker-page-offset:var(--distance-base)]"
                />
              </div>
            </BottomSheetPageNavigationContext.Provider>

            <SheetClose
              ref={closeButtonRef}
              className="absolute top-3.5 right-1.5 flex size-11 items-center justify-center rounded-sm text-ink-faint hover:bg-surface-hover hover:text-ink focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
            >
              <X className="size-5" aria-hidden />
              <span className="sr-only">{closeLabel}</span>
            </SheetClose>
          </DialogPrimitive.Popup>
        </PortalScope>
      </SheetPortal>
    )
  },
)
BottomSheetContent.displayName = 'BottomSheetContent'

export const BottomSheetTitle = React.forwardRef<
  HTMLHeadingElement,
  React.ComponentProps<typeof SheetTitle>
>(({ className, ...props }, ref) => (
  <SheetTitle
    ref={ref}
    className={cn('font-sans text-lg font-semibold text-ink', className)}
    {...props}
  />
))
BottomSheetTitle.displayName = 'BottomSheetTitle'

export const BottomSheetDescription = React.forwardRef<
  HTMLParagraphElement,
  React.ComponentProps<typeof SheetDescription>
>(({ className, ...props }, ref) => (
  <SheetDescription
    ref={ref}
    className={cn(
      'font-sans text-body leading-normal text-ink-faint',
      className,
    )}
    {...props}
  />
))
BottomSheetDescription.displayName = 'BottomSheetDescription'
