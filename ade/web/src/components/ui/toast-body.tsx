/**
 * What is in a toast. From T3 Code (apps/web/src/components/ui/toast.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's buttons, icons, colours and clipboard. Left
 * out: toasts tied to a thread, the look of a toast at an element, the
 * description that opens its details itself, and a second `onClose` (the
 * toast's own hears every way it closes).
 */
import { Toast } from '@base-ui/react/toast'
import {
  Check,
  ChevronDown,
  ChevronUp,
  CircleAlert,
  CircleCheck,
  Copy,
  Info,
  LoaderCircle,
  TriangleAlert,
} from '@iii-workers/icons'
import type { VariantProps } from 'class-variance-authority'
import { type ComponentPropsWithoutRef, type ReactNode, useState } from 'react'
import { Button, buttonVariants } from '@/components/shadcn/button'
import { copyTextToClipboard } from '@/lib/clipboard'
import { cn } from '@/lib/utils'
import {
  hasVisibleToastAction,
  isLongErrorToastDescription,
} from './toast-layout'

type ToastButtonVariant = NonNullable<
  VariantProps<typeof buttonVariants>['variant']
>

export interface ToastData {
  /** Instead of the icon of the toast's `type`. */
  leadingIcon?: ReactNode
  /** Closes by itself after this long in front of the person. */
  dismissAfterVisibleMs?: number
  /** Asked when that time is over: without a yes it begins again. */
  staysUnless?: () => boolean
  /** Whether it lies in front, or behind another one. */
  onReadable?: (readable: boolean) => void
  /** An error's text can be copied, unless this says no. */
  hideCopyButton?: boolean
  /** What is copied instead of the description. */
  copyText?: string
  additionalActions?: ReadonlyArray<{
    id: string
    props: ComponentPropsWithoutRef<'button'>
  }>
  secondaryActionProps?: ComponentPropsWithoutRef<'button'>
  /** Of the second action and the additional ones. */
  secondaryActionVariant?: ToastButtonVariant
  /** The description is written for the person and is read whole: a long error isn't cut. */
  fullDescription?: boolean
  /** More, behind "Show details". */
  expandableContent?: ReactNode
  expandableLabels?: { expand?: string; collapse?: string }
  /** Beside the text, or in a row under it. */
  actionLayout?: 'inline' | 'stacked-end'
  actionVariant?: ToastButtonVariant
}

/** The parts of a toast that say what is drawn in it. */
export interface ToastBody {
  type?: string
  description?: ReactNode
  actionProps?: ComponentPropsWithoutRef<'button'>
  data?: ToastData
}

const TOAST_ICONS: Record<string, ReactNode> = {
  error: <CircleAlert aria-hidden className="size-4 text-alert" />,
  info: <Info aria-hidden className="size-4 text-ink" />,
  loading: (
    <LoaderCircle
      aria-hidden
      className="size-4 animate-spin text-ink-faint motion-reduce:animate-none"
    />
  ),
  success: <CircleCheck aria-hidden className="size-4 text-ok" />,
  warning: <TriangleAlert aria-hidden className="size-4 text-warn" />,
}

function CopyErrorButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false)
  const label = copied ? 'Copied error' : 'Copy error'
  return (
    <Button
      size="icon-xs"
      variant="quiet"
      aria-label={label}
      // The console's tooltips lie under a toast.
      title={label}
      onClick={() => {
        void copyTextToClipboard(text).then((ok) => {
          if (!ok) return
          setCopied(true)
          window.setTimeout(() => setCopied(false), 1200)
        })
      }}
    >
      {copied ? (
        <Check aria-hidden className="text-ok" />
      ) : (
        <Copy aria-hidden />
      )}
    </Button>
  )
}

function ToastExpandToggle({
  open,
  onToggle,
  expandLabel,
  collapseLabel,
}: {
  open: boolean
  onToggle: () => void
  expandLabel: string
  collapseLabel: string
}) {
  return (
    <Button
      aria-expanded={open}
      className="-ml-2 self-start aria-expanded:bg-transparent"
      onClick={onToggle}
      size="xs"
      variant="quiet"
    >
      {open ? <ChevronUp aria-hidden /> : <ChevronDown aria-hidden />}
      {open ? collapseLabel : expandLabel}
    </Button>
  )
}

function ToastExpandableSection({
  children,
  labels,
}: {
  children: ReactNode
  labels: ToastData['expandableLabels']
}) {
  const [open, setOpen] = useState(false)
  return (
    <div className="flex min-w-0 flex-col">
      <ToastExpandToggle
        collapseLabel={labels?.collapse ?? 'Hide details'}
        expandLabel={labels?.expand ?? 'Show details'}
        onToggle={() => setOpen((prev) => !prev)}
        open={open}
      />
      {open ? (
        <div
          className="mt-2 max-h-40 min-h-0 overflow-y-auto overscroll-contain pr-0.5 select-text"
          // A finger scrolls the text here, it doesn't push the toast away.
          data-base-ui-swipe-ignore=""
        >
          {children}
        </div>
      ) : null}
    </div>
  )
}

const descriptionClass =
  'min-w-0 select-text wrap-break-word text-muted-foreground'

function ToastLongErrorDescription() {
  const [open, setOpen] = useState(false)
  return (
    <div className="flex min-w-0 flex-col">
      <Toast.Description
        className={cn(
          descriptionClass,
          open
            ? 'max-h-48 overflow-y-auto overscroll-contain pr-0.5'
            : 'line-clamp-4',
        )}
        data-base-ui-swipe-ignore={open ? '' : undefined}
      />
      <ToastExpandToggle
        collapseLabel="Show less"
        expandLabel="Show more"
        onToggle={() => setOpen((prev) => !prev)}
        open={open}
      />
    </div>
  )
}

function ToastDescriptionAndExpandable({ type, description, data }: ToastBody) {
  return (
    <>
      {!data?.fullDescription &&
      isLongErrorToastDescription(type, description) ? (
        <ToastLongErrorDescription />
      ) : (
        <Toast.Description className={descriptionClass} />
      )}
      {data?.expandableContent ? (
        <ToastExpandableSection labels={data.expandableLabels}>
          {data.expandableContent}
        </ToastExpandableSection>
      ) : null}
    </>
  )
}

function copyErrorText({ type, description, data }: ToastBody): string | null {
  if (type !== 'error' || data?.hideCopyButton) return null
  return (
    data?.copyText ?? (typeof description === 'string' ? description : null)
  )
}

export function ToastBodyContent({ toast }: { toast: ToastBody }) {
  const { actionProps, data } = toast
  const hasAction = hasVisibleToastAction(actionProps)
  const stacked = hasAction && data?.actionLayout === 'stacked-end'
  const icon = data?.leadingIcon ?? (toast.type && TOAST_ICONS[toast.type])
  const copyText = copyErrorText(toast)
  const additionalActions = data?.additionalActions ?? []
  const secondaryActionProps = data?.secondaryActionProps
  const secondaryVariant = data?.secondaryActionVariant ?? 'secondary'
  const hasTrailingControls =
    copyText !== null ||
    hasAction ||
    additionalActions.length > 0 ||
    secondaryActionProps !== undefined

  return (
    <div
      className={cn(
        'flex pl-3.5',
        stacked
          ? 'flex-col gap-2 py-2.5 pr-3.5'
          : 'items-center justify-between gap-1.5 py-3 pr-6',
      )}
    >
      <div
        className={cn(
          'flex min-h-0 min-w-0 flex-col gap-0.5',
          stacked ? 'pr-5' : 'flex-1',
        )}
      >
        <div className="flex min-w-0 gap-2">
          {icon ? (
            <div
              className="flex h-lh w-4 shrink-0 items-center justify-center"
              data-slot="toast-icon"
            >
              {icon}
            </div>
          ) : null}
          <Toast.Title className="min-w-0 font-medium wrap-break-word" />
        </div>
        <ToastDescriptionAndExpandable {...toast} />
      </div>
      {hasTrailingControls ? (
        <div
          className={cn(
            'flex items-center gap-1.5',
            stacked ? 'w-full flex-wrap justify-end' : 'shrink-0',
          )}
        >
          {copyText !== null ? <CopyErrorButton text={copyText} /> : null}
          {additionalActions.map(({ id, props }) => (
            <Button {...props} key={id} size="xs" variant={secondaryVariant} />
          ))}
          {secondaryActionProps ? (
            <Button
              {...secondaryActionProps}
              size="xs"
              variant={secondaryVariant}
            />
          ) : null}
          {hasAction ? (
            <Toast.Action
              className={cn(
                buttonVariants({ size: 'xs', variant: data?.actionVariant }),
                'shrink-0',
              )}
            />
          ) : null}
        </div>
      ) : null}
    </div>
  )
}
