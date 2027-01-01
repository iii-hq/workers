import { Select as SelectPrimitive } from '@base-ui/react/select'
import { Check, ChevronDown } from '@iii-workers/icons'
import type * as React from 'react'
import { useEffect, useId, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { SelectContent } from '@/components/shadcn/select'
import { composerPillClass } from '@/components/ui/ComposerPill'
import { useMediaQuery } from '@/hooks/use-media-query'
import { part } from '@/lib/parts'
import { cn } from '@/lib/utils'
import {
  BottomSheet,
  BottomSheetContent,
  useBottomSheetPageNavigation,
} from './BottomSheet'
import { SheetPage } from './SheetNavigation'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text, sheet vs popover),
// not pane layout; see viewport-breakpoint-conformance.test.ts.

interface SelectOption<T extends string> {
  value: T
  label: string
  /** Optional hover tooltip on the option row. */
  title?: string
  /** Supporting copy shown below the label in menus and mobile sheets. */
  description?: string
  disabled?: boolean
}

interface SelectGroup<T extends string> {
  label: string
  options: SelectOption<T>[]
}

interface SelectProps<T extends string> {
  /**
   * Current value. `undefined` (or any value that matches no option) renders
   * the `placeholder` rather than leaking the raw token into the trigger.
   */
  value: T | undefined
  options?: SelectOption<T>[]
  groups?: SelectGroup<T>[]
  onChange: (next: T) => void
  disabled?: boolean
  className?: string
  /** ID applied to the visible trigger so a `<label htmlFor>` can target it. */
  id?: string
  /** Form name. The controlled value is mirrored through a hidden input. */
  name?: string
  /** Stable configuration path applied to the visible trigger for deep-link focus. */
  'data-field'?: string
  /**
   * `inline` is the compact text-only trigger used in inline sentences and
   * setup controls. `pill` is the quiet toolbar pill beside the composer's
   * model and agent pickers: icon, label, chevron, tinted only while hovered
   * or open; 40px on touch, 32px on desktop.
   */
  appearance?: 'default' | 'inline' | 'pill'
  /** Overrides the trigger appearance's default chevron visibility. */
  showChevron?: boolean
  /** Forwarded to the trigger for screen-readers. */
  'aria-label'?: string
  /** Forwarded to the trigger; used to indicate the option list is still loading. */
  'aria-busy'?: boolean
  /** Forwarded to the trigger when the selected value failed validation. */
  'aria-invalid'?: React.AriaAttributes['aria-invalid']
  /** IDs of validation or supporting text associated with the trigger. */
  'aria-describedby'?: string
  /** Optional placeholder shown when no `value` matches an option. */
  placeholder?: string
  /** Heading used by the mobile sheet or in-sheet drill-in page. */
  sheetTitle?: React.ReactNode
  /** Optional supporting copy under the mobile sheet heading. */
  sheetDescription?: React.ReactNode
  /**
   * Render a leading option that clears the selection. Picking it calls
   * `onClear` (not `onChange`), so the consumer decides what "empty" means
   * (e.g. set the field back to `undefined`). Off by default so existing
   * single-choice pickers like `ModelPicker` are unaffected.
   */
  allowEmpty?: boolean
  /** Label for the `allowEmpty` option. Defaults to `none`. */
  emptyLabel?: string
  /** Called when the `allowEmpty` option is picked. Required to do anything useful when `allowEmpty` is set. */
  onClear?: () => void
  /**
   * Replace the default `<Label>` rendering for each group. The returned
   * node is mounted inside `<SelectPrimitive.Group>` so labelling
   * semantics are preserved as long as the renderer includes a
   * `SelectPrimitive.Label` (or another labelling element).
   */
  renderGroupHeader?: (group: SelectGroup<T>) => React.ReactNode
  /**
   * Classes for the desktop popup. The popup is as wide as the trigger by
   * default; a compact trigger whose options carry descriptions widens it.
   */
  popupClassName?: string
  /** Icon or mark shown before the selected label in the desktop trigger. */
  leading?: React.ReactNode
}

export type { SelectGroup, SelectOption }

/**
 * Sentinel value for the `allowEmpty` option. Radix forbids an `Item` with
 * an empty-string value (it reserves `""` for the cleared/placeholder state),
 * so the clear affordance rides on a non-colliding marker that we intercept
 * in `onValueChange` before it reaches the consumer's `onChange`.
 */
const EMPTY_VALUE = '\u0000empty'

/**
 * Adaptive select: a Radix popper on desktop, a bottom sheet on mobile, or an
 * in-sheet detail page when it already lives inside `BottomSheetContent`.
 * Every presentation keeps the console's interface type and color tokens
 * instead of inheriting the OS' native-select treatment.
 *
 * Keeps the same external API the native version had: pass either `options`
 * (flat list) or `groups` (sectioned). `value`, `onChange`, `disabled` and
 * the two aria props flow through unchanged so existing consumers
 * (`ModelPicker`, the primitives gallery) don't need to be touched.
 *
 * A value that matches no option (including `undefined`) shows the
 * `placeholder` instead of the raw token, the trigger truncates long labels,
 * and `allowEmpty` adds a leading clear option.
 */
export function Select<T extends string>({
  value,
  options,
  groups,
  onChange,
  disabled,
  className,
  id,
  name,
  'data-field': dataField,
  appearance = 'default',
  showChevron,
  placeholder,
  sheetTitle,
  sheetDescription,
  allowEmpty,
  emptyLabel,
  onClear,
  renderGroupHeader,
  popupClassName,
  leading,
  ...aria
}: SelectProps<T>) {
  const [open, setOpen] = useState(false)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const [panelBoundary, setPanelBoundary] = useState<Element | null>(null)
  const embeddedPageRef = useRef<HTMLDivElement>(null)
  const pageId = useId()
  const pageTitleId = `${pageId}-title`
  const pageDescriptionId = `${pageId}-description`
  const mobileSheet = useMediaQuery('(max-width: 767px)')
  const pageNavigation = useBottomSheetPageNavigation()
  const embeddedInSheet = mobileSheet && pageNavigation !== null
  const closeSheetPage = pageNavigation?.closePage

  // Pre-flatten so the trigger can resolve `value -> label` without an extra
  // children-walk inside Radix.
  const flatOptions: SelectOption<T>[] = groups
    ? groups.flatMap((g) => g.options)
    : (options ?? [])
  const selected = flatOptions.find((o) => o.value === value)
  // Feed Radix `""` when nothing matches so it shows the placeholder instead
  // of rendering the raw (possibly `undefined`) token.
  const rootValue = selected ? (value as string) : null

  const heading = sheetTitle ?? aria['aria-label'] ?? 'Select option'
  const chevronVisible = showChevron ?? appearance !== 'inline'
  const triggerClassName = cn(
    appearance === 'inline' &&
      'relative inline-flex min-h-5.5 min-w-0 items-center border-dashed border-b border-ink-faint/50 px-0.5 font-inter text-base font-medium text-ink hover:border-input focus-visible:outline-none focus-visible:ring-3 focus-visible:ring-ring/50 data-[state=open]:border-input sm:text-sm',
    appearance === 'pill' && composerPillClass,
    appearance === 'default' &&
      'inline-flex h-12 max-w-full min-w-0 items-center justify-between gap-x-2 rounded-md border border-transparent bg-surface px-3 font-inter text-base text-ink hover:bg-surface-active focus:border-ring focus:outline-none data-[state=open]:border-ring data-[placeholder]:text-ink-ghost sm:h-9 sm:text-sm',
    disabled && 'pointer-events-none opacity-40',
    className,
  )

  function handleValueChange(next: string) {
    if (allowEmpty && next === EMPTY_VALUE) {
      onClear?.()
      return
    }
    onChange(next as T)
  }

  function handleOpenChange(nextOpen: boolean) {
    setOpen(nextOpen)
    if (nextOpen)
      setPanelBoundary(
        triggerRef.current?.closest('[data-workspace-panel]') ?? null,
      )
    if (!embeddedInSheet || !pageNavigation) return
    if (nextOpen) {
      pageNavigation.openPage(
        pageId,
        pageTitleId,
        sheetDescription ? pageDescriptionId : undefined,
      )
    } else pageNavigation.closePage(pageId)
  }

  function closeMobilePicker(restoreFocus: boolean) {
    setOpen(false)
    if (embeddedInSheet) pageNavigation?.closePage(pageId)
    if (restoreFocus) {
      window.requestAnimationFrame(() => triggerRef.current?.focus())
    }
  }

  function handleMobileValueChange(next: string) {
    if (next !== rootValue) handleValueChange(next)
    closeMobilePicker(embeddedInSheet)
  }

  useEffect(() => {
    if (!disabled || !open) return
    setOpen(false)
    closeSheetPage?.(pageId)
  }, [closeSheetPage, disabled, open, pageId])

  useEffect(
    () => () => {
      closeSheetPage?.(pageId)
    },
    [closeSheetPage, pageId],
  )

  useEffect(() => {
    if (!embeddedInSheet || !open || pageNavigation?.activePageId !== pageId) {
      return
    }
    const frame = window.requestAnimationFrame(() => {
      embeddedPageRef.current?.querySelector('button')?.focus()
    })
    return () => window.cancelAnimationFrame(frame)
  }, [embeddedInSheet, open, pageId, pageNavigation?.activePageId])

  const mobilePanel = (
    <SelectSheetPanel
      value={rootValue ?? ''}
      options={options}
      groups={groups}
      allowEmpty={allowEmpty}
      emptyLabel={emptyLabel}
      disabled={disabled}
      label={typeof heading === 'string' ? heading : aria['aria-label']}
      onChange={handleMobileValueChange}
    />
  )

  if (mobileSheet) {
    const trigger = (
      <button
        ref={triggerRef}
        {...part('select.trigger')}
        id={id}
        type="button"
        data-field={dataField}
        aria-label={aria['aria-label']}
        aria-busy={aria['aria-busy']}
        aria-invalid={aria['aria-invalid']}
        aria-describedby={aria['aria-describedby']}
        aria-haspopup={embeddedInSheet ? undefined : 'dialog'}
        aria-expanded={open}
        data-state={open ? 'open' : 'closed'}
        data-placeholder={selected ? undefined : ''}
        disabled={disabled}
        onClick={() => handleOpenChange(!open)}
        className={triggerClassName}
      >
        {leading ? (
          <span aria-hidden className="flex shrink-0 items-center">
            {leading}
          </span>
        ) : null}
        <span className="min-w-0 flex-1 truncate text-left">
          {selected?.label ?? placeholder}
        </span>
        {chevronVisible ? (
          <span aria-hidden className="shrink-0 text-ink-faint">
            <ChevronDown size={16} strokeWidth={1} />
          </span>
        ) : (
          <span
            className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
            aria-hidden="true"
          />
        )}
      </button>
    )

    if (embeddedInSheet) {
      const pagePortal =
        pageNavigation?.pageHost && pageNavigation.renderedPageId === pageId
          ? createPortal(
              <div
                ref={embeddedPageRef}
                className="flex min-h-0 flex-1 flex-col"
              >
                <SheetPage
                  title={heading}
                  description={sheetDescription}
                  titleId={pageTitleId}
                  descriptionId={
                    sheetDescription ? pageDescriptionId : undefined
                  }
                  dialogSemantics={false}
                  onBack={() => closeMobilePicker(true)}
                  backLabel={`Back from ${typeof heading === 'string' ? heading : 'options'}`}
                  contentClassName="px-3 pb-1"
                >
                  {mobilePanel}
                </SheetPage>
              </div>,
              pageNavigation.pageHost,
            )
          : null

      return (
        <>
          {name ? (
            <input
              type="hidden"
              name={name}
              value={value ?? ''}
              disabled={disabled}
            />
          ) : null}
          {trigger}
          {pagePortal}
        </>
      )
    }

    return (
      <>
        {name ? (
          <input
            type="hidden"
            name={name}
            value={value ?? ''}
            disabled={disabled}
          />
        ) : null}
        {trigger}
        <BottomSheet open={open} onOpenChange={handleOpenChange}>
          <BottomSheetContent
            heading={heading}
            description={sheetDescription}
            closeLabel={`Close ${typeof heading === 'string' ? heading : 'select'}`}
          >
            <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-1">
              {mobilePanel}
            </div>
          </BottomSheetContent>
        </BottomSheet>
      </>
    )
  }

  return (
    <>
      {name ? (
        <input
          type="hidden"
          name={name}
          value={value ?? ''}
          disabled={disabled}
        />
      ) : null}
      <SelectPrimitive.Root
        value={rootValue}
        onValueChange={(next) => handleValueChange(next ?? '')}
        open={open}
        onOpenChange={handleOpenChange}
        disabled={disabled}
      >
        <SelectPrimitive.Trigger
          {...part('select.trigger')}
          ref={triggerRef}
          id={id}
          data-field={dataField}
          aria-label={aria['aria-label']}
          aria-busy={aria['aria-busy']}
          aria-invalid={aria['aria-invalid']}
          aria-describedby={aria['aria-describedby']}
          className={triggerClassName}
        >
          {/* The wrapper is the flex item (`flex-1 min-w-0`) and owns the
 ellipsis, keeping the label on one line so the trigger stays at
 its fixed height. */}
          {leading ? (
            <span
              aria-hidden
              data-slot="select-leading"
              className="flex shrink-0 items-center"
            >
              {leading}
            </span>
          ) : null}
          <span
            data-slot="select-label"
            className="min-w-0 flex-1 truncate text-left"
          >
            <SelectPrimitive.Value placeholder={placeholder}>
              {selected?.label}
            </SelectPrimitive.Value>
          </span>
          {chevronVisible ? (
            <SelectPrimitive.Icon
              render={
                <span
                  aria-hidden
                  data-slot="select-chevron"
                  className="shrink-0 text-ink-faint"
                >
                  <ChevronDown size={16} strokeWidth={1} />
                </span>
              }
            />
          ) : (
            <span
              className="pointer-events-none absolute top-1/2 left-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
              aria-hidden="true"
            />
          )}
        </SelectPrimitive.Trigger>

        {/* The shadcn (Base UI) list: portalled under the worker's scope,
 aligned to the trigger, with the scroll arrows built in. */}
        <SelectContent
          align="start"
          alignItemWithTrigger={false}
          collisionBoundary={panelBoundary ?? undefined}
          className={cn(
            'max-h-[min(60vh,var(--available-height))] p-1 text-base sm:text-sm',
            popupClassName,
          )}
        >
          {allowEmpty ? (
            <SelectItem value={EMPTY_VALUE} label={emptyLabel ?? 'None'} />
          ) : null}
          {groups
            ? groups.map((g) => (
                <SelectPrimitive.Group key={g.label} {...part('select.group')}>
                  {renderGroupHeader ? (
                    renderGroupHeader(g)
                  ) : (
                    <SelectPrimitive.GroupLabel
                      {...part('select.label')}
                      className="px-2 pt-2 pb-1 text-xs font-medium text-ink-faint"
                    >
                      {g.label}
                    </SelectPrimitive.GroupLabel>
                  )}
                  {g.options.map((opt) => (
                    <SelectItem
                      key={opt.value}
                      value={opt.value}
                      label={opt.label}
                      title={opt.title}
                      description={opt.description}
                      disabled={opt.disabled}
                    />
                  ))}
                </SelectPrimitive.Group>
              ))
            : (options ?? []).map((opt) => (
                <SelectItem
                  key={opt.value}
                  value={opt.value}
                  label={opt.label}
                  title={opt.title}
                  description={opt.description}
                  disabled={opt.disabled}
                />
              ))}
        </SelectContent>
      </SelectPrimitive.Root>
    </>
  )
}

interface SelectSheetPanelProps<T extends string> {
  value: string
  options?: SelectOption<T>[]
  groups?: SelectGroup<T>[]
  allowEmpty?: boolean
  emptyLabel?: string
  disabled?: boolean
  label?: string
  onChange: (next: string) => void
}

function SelectSheetPanel<T extends string>({
  value,
  options,
  groups,
  allowEmpty,
  emptyLabel,
  disabled,
  label = 'Options',
  onChange,
}: SelectSheetPanelProps<T>) {
  const name = useId()
  const emptyOption: SelectOption<string> = {
    value: EMPTY_VALUE,
    label: emptyLabel ?? 'None',
  }

  function optionRow(option: SelectOption<string>) {
    const selected =
      option.value === EMPTY_VALUE ? value === '' : option.value === value
    return (
      <label
        key={option.value}
        {...part('sheet.radio-item')}
        data-selected={selected || undefined}
        onClick={(event) => {
          if (!selected || disabled || option.disabled) return
          // Checked radios do not emit change. Dismiss on activation while
          // preventing the label from forwarding another click to its input.
          event.preventDefault()
          onChange(option.value)
        }}
        className={cn(
          'relative flex min-h-14 w-full min-w-0 cursor-pointer items-center gap-3 px-3 py-2 text-left font-inter text-base ink-row-ink hover:bg-surface-hover has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-inset has-[:focus-visible]:ring-ring/50 data-selected:[--row-ink:var(--selected-ink)] data-selected:[--row-weight:var(--selected-weight)]',
          (disabled || option.disabled) &&
            'pointer-events-none cursor-default opacity-40',
        )}
      >
        <input
          type="radio"
          name={name}
          value={option.value}
          checked={selected}
          disabled={disabled || option.disabled}
          onChange={() => onChange(option.value)}
          className="sr-only"
        />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="[font-weight:var(--row-weight,var(--font-weight-medium))]">
            {option.label}
          </span>
          {option.description || option.title ? (
            <span className="text-sm leading-relaxed text-ink-faint">
              {option.description ?? option.title}
            </span>
          ) : null}
        </span>
        {selected ? (
          <Check
            {...part('sheet.tick')}
            className="size-5 shrink-0 text-ink [visibility:var(--selected-tick,inherit)]"
            aria-hidden
          />
        ) : null}
      </label>
    )
  }

  if (groups) {
    return (
      <div className="space-y-3">
        {allowEmpty ? (
          <fieldset
            disabled={disabled}
            {...part('sheet.list')}
            className="divide-y divide-row-line overflow-hidden rounded-lg bg-surface ring-1 ring-inset ring-edge"
          >
            <legend className="sr-only">{label}</legend>
            {optionRow(emptyOption)}
          </fieldset>
        ) : null}
        {groups.map((group) => (
          <fieldset key={group.label} disabled={disabled}>
            <legend
              {...part('sheet.label')}
              className="px-1 pb-1 font-inter text-sm font-medium text-ink-faint"
            >
              {group.label}
            </legend>
            <div
              {...part('sheet.list')}
              className="divide-y divide-row-line overflow-hidden rounded-lg bg-surface ring-1 ring-inset ring-edge"
            >
              {group.options.map((option) => optionRow(option))}
            </div>
          </fieldset>
        ))}
      </div>
    )
  }

  return (
    <fieldset
      disabled={disabled}
      {...part('sheet.list')}
      className="divide-y divide-row-line overflow-hidden rounded-lg bg-surface ring-1 ring-inset ring-edge"
    >
      <legend className="sr-only">{label}</legend>
      {allowEmpty ? optionRow(emptyOption) : null}
      {(options ?? []).map((option) => optionRow(option))}
    </fieldset>
  )
}

interface SelectItemProps {
  value: string
  label: string
  title?: string
  description?: string
  disabled?: boolean
}

function SelectItem({
  value,
  label,
  title,
  description,
  disabled,
}: SelectItemProps) {
  return (
    <SelectPrimitive.Item
      {...part('select.item')}
      value={value}
      title={title}
      disabled={disabled}
      className={cn(
        // The check sits at the right, as in the shadcn item, so the text
        // starts at the row's edge instead of behind a 28px empty column.
        // `pr-8` keeps long labels clear of it (8px inset + 16px check + gap).
        'relative flex min-h-12 cursor-pointer select-none items-center rounded-md py-2 pr-8 pl-2 outline-none sm:min-h-0 sm:py-[calc((var(--spacing-row-md)-1.25rem)/2)]',
        'data-highlighted:bg-surface-hover data-highlighted:text-foreground',
        'ink-row',
        'data-selected:[font-weight:var(--selected-weight,inherit)] data-selected:ink-selected-foreground',
        'data-disabled:pointer-events-none data-disabled:opacity-40',
      )}
    >
      <SelectPrimitive.ItemIndicator
        render={
          <span
            {...part('select.tick')}
            className="absolute right-2 top-1/2 -translate-y-1/2 text-ink [visibility:var(--selected-tick,inherit)]"
          />
        }
      >
        <Check size={16} aria-hidden />
      </SelectPrimitive.ItemIndicator>
      <div className="min-w-0">
        <SelectPrimitive.ItemText>{label}</SelectPrimitive.ItemText>
        {description ? (
          <div className="truncate text-xs leading-[1.5] text-ink-faint">
            {description}
          </div>
        ) : null}
      </div>
    </SelectPrimitive.Item>
  )
}
