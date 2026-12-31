import { ArrowLeft, Check, ChevronRight } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useId,
  useRef,
  useState,
} from 'react'
import { cn } from '@/lib/utils'
import { BottomSheetDescription, BottomSheetTitle } from './BottomSheet'

/**
 * How the parts below are sized: for a finger in a sheet, or like the rows of
 * a menu when the same pages open in a popover on a desktop.
 */
export const SheetDensityContext = createContext<'touch' | 'menu'>('touch')

const useMenuDensity = () => useContext(SheetDensityContext) === 'menu'

/**
 * A tiny, presentation-agnostic history stack for sheets with drill-in pages.
 * Consumers own the page ids and render the active page, so navigation never
 * creates another portal, overlay, or dialog layer.
 */
export function useSheetNavigation<Page extends string>(rootPage: Page) {
  const [stack, setStack] = useState<readonly Page[]>([rootPage])
  const page = stack.at(-1) ?? rootPage

  const push = useCallback((next: Page) => {
    setStack((current) =>
      current.at(-1) === next ? current : [...current, next],
    )
  }, [])

  const back = useCallback(() => {
    setStack((current) => (current.length > 1 ? current.slice(0, -1) : current))
  }, [])

  const reset = useCallback(() => setStack([rootPage]), [rootPage])

  return {
    page,
    depth: stack.length,
    canGoBack: stack.length > 1,
    push,
    back,
    reset,
  }
}

interface SheetPageProps {
  title: ReactNode
  description?: ReactNode
  titleId?: string
  descriptionId?: string
  /** Use plain headings when another Dialog.Title already owns the sheet. */
  dialogSemantics?: boolean
  onBack?: () => void
  backLabel?: string
  /** False where the page has something better to start with. */
  focusBack?: boolean
  children: ReactNode
  className?: string
  contentClassName?: string
}

/** One navigable page inside an existing BottomSheetContent. */
export function SheetPage({
  title,
  description,
  titleId,
  descriptionId,
  dialogSemantics = true,
  onBack,
  backLabel = 'Back',
  focusBack = true,
  children,
  className,
  contentClassName,
}: SheetPageProps) {
  const menu = useMenuDensity()
  const backButtonRef = useRef<HTMLButtonElement>(null)
  const hasBack = onBack !== undefined

  useEffect(() => {
    if (!hasBack || !focusBack) return
    const frame = window.requestAnimationFrame(() => {
      backButtonRef.current?.focus()
    })
    return () => window.cancelAnimationFrame(frame)
  }, [hasBack, focusBack])

  return (
    <div className={cn('flex min-h-0 min-w-0 flex-1 flex-col', className)}>
      <div
        className={cn(
          'flex shrink-0 items-start gap-2',
          menu ? 'p-2' : 'px-4 pb-4 pr-14',
        )}
      >
        {onBack ? (
          <button
            ref={backButtonRef}
            type="button"
            onClick={onBack}
            aria-label={backLabel}
            className="relative flex size-8 shrink-0 items-center justify-center rounded-sm text-ink-faint hover:bg-surface-hover hover:text-ink focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
          >
            <span
              className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
              aria-hidden="true"
            />
            <ArrowLeft className="size-4 shrink-0" aria-hidden />
          </button>
        ) : null}
        <div className={cn('min-w-0 flex-1', onBack && 'pt-0.5')}>
          {dialogSemantics && !menu ? (
            <BottomSheetTitle {...(titleId ? { id: titleId } : {})}>
              {title}
            </BottomSheetTitle>
          ) : (
            <h2
              id={titleId}
              className={cn(
                'text-ink',
                menu
                  ? 'text-sm font-medium'
                  : 'font-sans text-lg font-semibold',
              )}
            >
              {title}
            </h2>
          )}
          {description ? (
            dialogSemantics && !menu ? (
              <BottomSheetDescription
                {...(descriptionId ? { id: descriptionId } : {})}
              >
                {description}
              </BottomSheetDescription>
            ) : (
              <p
                id={descriptionId}
                className={cn(
                  'text-ink-faint',
                  menu ? 'text-xs' : 'font-sans text-base leading-relaxed',
                )}
              >
                {description}
              </p>
            )
          ) : null}
        </div>
      </div>
      <div
        className={cn(
          'min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain',
          contentClassName,
        )}
      >
        {children}
      </div>
    </div>
  )
}

interface SheetMenuGroupProps {
  children: ReactNode
  className?: string
}

const TOUCH_GROUP =
  // The edge lies over the rows: one that is pressed would paint over it.
  "relative divide-y divide-edge overflow-hidden rounded-lg bg-surface after:pointer-events-none after:absolute after:inset-0 after:rounded-lg after:ring-1 after:ring-inset after:ring-edge after:content-['']"

export function SheetMenuGroup({ children, className }: SheetMenuGroupProps) {
  const menu = useMenuDensity()
  return (
    <div className={cn(menu ? 'flex flex-col' : TOUCH_GROUP, className)}>
      {children}
    </div>
  )
}

interface SheetMenuRowProps {
  label: ReactNode
  value?: ReactNode
  icon?: ReactNode
  onClick: () => void
  disabled?: boolean
  showChevron?: boolean
  className?: string
}

export function SheetMenuRow({
  label,
  value,
  icon,
  onClick,
  disabled,
  showChevron = true,
  className,
}: SheetMenuRowProps) {
  const menu = useMenuDensity()
  return (
    <button
      type="button"
      data-sheet-choice=""
      onClick={onClick}
      disabled={disabled}
      className={cn(
        'flex w-full min-w-0 items-center text-left font-sans text-ink',
        menu
          ? 'min-h-8 gap-2 rounded-sm px-2 text-sm'
          : 'min-h-14 gap-3 px-3 text-base',
        'hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-40',
        className,
      )}
    >
      {icon ? <span className="shrink-0 text-ink-faint">{icon}</span> : null}
      <span className="min-w-0 flex-1 font-medium">{label}</span>
      {value ? (
        <span className="min-w-0 max-w-[55%] truncate text-ink-faint">
          {value}
        </span>
      ) : null}
      {showChevron ? (
        <ChevronRight className="size-4 shrink-0 text-ink-faint" aria-hidden />
      ) : null}
    </button>
  )
}

export interface SheetOption<Value extends string> {
  value: Value
  label: ReactNode
  description?: ReactNode
  icon?: ReactNode
  disabled?: boolean
}

interface SheetOptionListProps<Value extends string> {
  /** `null`: none is chosen. */
  value: Value | null
  options: readonly SheetOption<Value>[]
  onChange: (value: Value) => void
  /** A tap on the option already selected, which `onChange` never hears. */
  onReselect?: (value: Value) => void
  disabled?: boolean
  className?: string
}

/** Reusable radio-style option list for a drill-in sheet page. */
export function SheetOptionList<Value extends string>({
  value,
  options,
  onChange,
  onReselect,
  disabled,
  className,
}: SheetOptionListProps<Value>) {
  const name = useId()
  const menu = useMenuDensity()
  return (
    <div className={cn(menu ? 'flex flex-col' : TOUCH_GROUP, className)}>
      {options.map((option) => {
        const selected = option.value === value
        return (
          <label
            key={option.value}
            className={cn(
              'relative flex w-full min-w-0 cursor-pointer items-center text-left font-sans text-ink',
              menu
                ? 'min-h-8 gap-2 rounded-sm px-2 py-1.5 text-sm'
                : 'min-h-14 gap-3 px-3 py-2 text-base',
              'hover:bg-surface-hover has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-inset has-[:focus-visible]:ring-ring/50',
              (disabled || option.disabled) &&
                'pointer-events-none cursor-default opacity-40',
            )}
          >
            <input
              type="radio"
              data-sheet-choice=""
              name={name}
              value={option.value}
              checked={selected}
              disabled={disabled || option.disabled}
              onChange={() => onChange(option.value)}
              onClick={() => {
                if (selected) onReselect?.(option.value)
              }}
              className="sr-only"
            />
            {option.icon ? (
              <span className="shrink-0 text-ink-faint">{option.icon}</span>
            ) : null}
            <span className="flex min-w-0 flex-1 flex-col">
              <span className="font-medium">{option.label}</span>
              {option.description ? (
                <span
                  className={cn(
                    'text-ink-faint',
                    menu ? 'text-xs' : 'text-base leading-relaxed',
                  )}
                >
                  {option.description}
                </span>
              ) : null}
            </span>
            {selected ? (
              <Check
                className={cn('shrink-0 text-ink', menu ? 'size-4' : 'size-5')}
                aria-hidden
              />
            ) : null}
          </label>
        )
      })}
    </div>
  )
}
