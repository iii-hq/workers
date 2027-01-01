import {
  Check,
  ChevronLeft,
  CircleAlert,
  LoaderCircle,
  X,
} from '@iii-workers/icons'
import {
  type ComponentProps,
  createContext,
  type ReactNode,
  type RefObject,
  useContext,
  useEffect,
  useRef,
} from 'react'
import { DialogClose } from '@/components/shadcn/dialog'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { IconButton } from '@/components/ui/IconButton'
import { useKeyboardLift } from '@/hooks/use-keyboard-lift'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { useVisualViewportFit } from '@/hooks/use-visual-viewport-fit'
import { cn } from '@/lib/utils'

// viewport: phone chrome — a chat's forms are bottom sheets with 44px
// actions in the phone layout and centred dialogs from there up; see
// viewport-breakpoint-conformance.test.ts.

/*
 * The frame of the chat's forms: a sign-in, an account, a conversation's
 * details. The title and the actions stay put and only the body scrolls, so
 * the action is on screen on the smallest phone with the keyboard up.
 */

/** Whether the sheet covers the screen, which brings no margins of its own. */
const ScreenContext = createContext(false)

/* Both are mounted inside the popup, so the ref is set when the hook reads it. */
export function KeyboardLift({
  popup,
}: {
  popup: RefObject<HTMLElement | null>
}) {
  useKeyboardLift(popup)
  return null
}
function FitToViewport({ popup }: { popup: RefObject<HTMLElement | null> }) {
  useVisualViewportFit(popup)
  return null
}

function CloseButton() {
  return (
    <DialogClose
      render={<IconButton label="Close" size="touch" tooltip={false} />}
    >
      <X aria-hidden className="size-5" />
    </DialogClose>
  )
}

export function ChatSheetContent({
  ref,
  width = 'md',
  screen = false,
  centred = false,
  initialFocus,
  children,
  ...props
}: Omit<
  ComponentProps<typeof FormDialogContent>,
  'className' | 'ref' | 'variant' | 'showCloseButton'
> & {
  ref?: RefObject<HTMLDivElement | null>
  width?: 'sm' | 'md' | 'lg'
  /** The whole screen, following the keyboard: its header has the close button. */
  screen?: boolean
  /** A question before something is lost: centred on a phone as well. */
  centred?: boolean
}) {
  const own = useRef<HTMLDivElement>(null)
  const popup = ref ?? own
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  return (
    <FormDialogContent
      ref={popup}
      variant={screen ? 'screen' : centred ? 'default' : 'sheet'}
      showCloseButton={!screen && !phone}
      // The sheet itself, unless a caller names a field: a field raises a
      // phone's keyboard over what the person came to read, and the first
      // button would be the close one, with its tooltip open.
      initialFocus={initialFocus ?? popup}
      className={
        screen
          ? undefined
          : width === 'sm'
            ? 'flex flex-col overflow-hidden [--dialog-max-width:min(27.5rem,calc(100vw-2rem))] sm:max-h-[min(40rem,calc(100dvh-2rem))]'
            : width === 'lg'
              ? 'flex flex-col overflow-hidden [--dialog-max-width:min(46rem,calc(100vw-2rem))] sm:max-h-[min(44rem,calc(100dvh-2rem))]'
              : 'flex flex-col overflow-hidden [--dialog-max-width:min(30rem,calc(100vw-2rem))] sm:max-h-[min(40rem,calc(100dvh-2rem))]'
      }
      {...props}
    >
      {screen ? (
        <FitToViewport popup={popup} />
      ) : centred ? null : (
        <KeyboardLift popup={popup} />
      )}
      {centred ? (
        // The sheet brings 8px of its own around the parts; a dialog none.
        <div className="flex min-h-0 flex-col max-sm:p-3">{children}</div>
      ) : (
        <ScreenContext value={screen}>{children}</ScreenContext>
      )}
      {phone && !screen ? (
        <div className="absolute top-3 right-1.5">
          <CloseButton />
        </div>
      ) : null}
    </FormDialogContent>
  )
}

export function ChatSheetHeader({
  title,
  subtitle,
  subtitleId,
  leading,
  live = false,
  screen = false,
  onBack,
}: {
  title: ReactNode
  subtitle?: ReactNode
  subtitleId?: string
  /** Before the title: how it ended (`SheetMark`). */
  leading?: ReactNode
  /** The title says how it ended: a screen reader hears it change. */
  live?: boolean
  /** The bar of a `screen` sheet. */
  screen?: boolean
  /** A page one level in: the chevron that goes back takes the focus. */
  onBack?: () => void
}) {
  const backRef = useRef<HTMLButtonElement>(null)
  const nested = onBack !== undefined
  useEffect(() => {
    if (nested) backRef.current?.focus({ preventScroll: true })
  }, [nested])
  return (
    <div
      className={cn(
        'flex shrink-0 items-center gap-3',
        screen
          ? 'app-safe-top min-h-14 border-b border-edge pr-1 pl-4'
          : nested
            ? '-mt-2 min-h-11 pr-12 pb-2'
            : 'px-5 pt-5 pr-14 pb-4 max-sm:px-2 max-sm:pt-1.5 max-sm:pr-12 max-sm:pb-3',
      )}
    >
      {onBack ? (
        <IconButton
          ref={backRef}
          label="Back"
          size="touch"
          tooltip={false}
          className="-mr-2"
          onClick={onBack}
        >
          <ChevronLeft aria-hidden className="size-5" />
        </IconButton>
      ) : null}
      {leading}
      <div
        aria-live={live ? 'polite' : undefined}
        className="flex min-w-0 flex-1 flex-col gap-1"
      >
        <FormDialogTitle>
          <span
            className={cn(
              'block',
              screen ? 'text-base' : 'max-sm:text-lg max-sm:leading-6',
            )}
          >
            {title}
          </span>
        </FormDialogTitle>
        {subtitle ? (
          <FormDialogDescription id={subtitleId}>
            {subtitle}
          </FormDialogDescription>
        ) : null}
      </div>
      {screen ? <CloseButton /> : null}
    </div>
  )
}

/** The part that scrolls. */
export function ChatSheetBody({ className, ...props }: ComponentProps<'div'>) {
  const screen = useContext(ScreenContext)
  return (
    <div
      className={cn(
        'flex min-h-0 min-w-0 flex-col gap-4 overflow-y-auto overscroll-contain pb-1',
        screen ? 'px-4' : 'px-5 max-sm:px-2',
        className,
      )}
      {...props}
    />
  )
}

/** The actions: equal halves under a thumb, at the right with a pointer. */
export function ChatSheetActions({
  ruled = false,
  inline = false,
  stacked = false,
  className,
  ...props
}: ComponentProps<'div'> & {
  /** A hairline above, where a long body scrolls under the actions. */
  ruled?: boolean
  /** The last row of the body, which brings the margins. */
  inline?: boolean
  /** A label with a name in it needs the phone's whole width: the last on top. */
  stacked?: boolean
}) {
  return (
    <div
      className={cn(
        'flex shrink-0 items-center justify-end gap-2',
        stacked
          ? 'max-sm:flex-col-reverse max-sm:items-stretch'
          : 'max-sm:grid max-sm:auto-cols-fr max-sm:grid-flow-col',
        inline ? 'pb-4' : 'px-5 pt-4 pb-5 max-sm:px-2 max-sm:pt-3 max-sm:pb-1',
        ruled && 'border-t border-edge',
        className,
      )}
      {...props}
    />
  )
}

/** The size of a sheet's actions: 44px on a phone, 36px with a pointer. */
export function useActionSize(): 'touch' | 'lg' {
  return useMediaQuery(MOBILE_LAYOUT_QUERY) ? 'touch' : 'lg'
}

/** How it ended, beside the title that says it in words. */
export function SheetMark({ kind }: { kind: 'done' | 'failed' }) {
  return (
    <span
      aria-hidden
      className={cn(
        'flex size-9 shrink-0 items-center justify-center rounded-full',
        kind === 'done' ? 'bg-ok-muted text-ok' : 'bg-alert-muted text-alert',
      )}
    >
      {kind === 'done' ? (
        <Check className="size-5" />
      ) : (
        <CircleAlert className="size-5" />
      )}
    </span>
  )
}

/** Something is running: its words, and a spinner beside them. */
export function SheetStatus({ children }: { children: ReactNode }) {
  return (
    <p role="status" className="flex items-start gap-2 text-sm text-ink-faint">
      <LoaderCircle
        aria-hidden
        className="mt-0.5 size-4 shrink-0 animate-spin motion-reduce:animate-none"
      />
      <span className="min-w-0">{children}</span>
    </p>
  )
}

/** What went wrong, in red and with its icon. */
export function SheetError({ children }: { children: ReactNode }) {
  return (
    <p role="alert" className="flex items-start gap-2 text-sm text-alert">
      <CircleAlert aria-hidden className="mt-0.5 size-4 shrink-0" />
      <span className="min-w-0 break-words">{children}</span>
    </p>
  )
}
