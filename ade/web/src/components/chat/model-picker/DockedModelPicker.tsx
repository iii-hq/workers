/**
 * The picker's rows with the effort column beside them and one last line under
 * both: the inside of the popup, and of the phone's settings sheet.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { type ReactNode, type RefObject, useEffect, useRef } from 'react'
import { cn } from '@/lib/utils'
import { usePickerLook } from '@/lib/model-picker-look'
import { DockedPickerContext } from './docked-context'
import type { ModelPick, ModelPickerContentProps } from './lib/picker-props'
import { LookChoice } from './LookChoice'
import { ModelPickerContent } from './ModelPickerContent'
import { LOOKS } from './looks'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

export interface DockedModelPickerProps
  extends Omit<ModelPickerContentProps, 'docked' | 'onFocusEffort'> {
  modelLabel: string
  /** Absent for a picker that chooses no effort (a worker's form). */
  effortColumn?: ReactNode
  /** Under both columns, as wide as they are. */
  footer?: ReactNode
  /** The last line: usable also while nothing can be changed. */
  details?: ReactNode
  /** The model's options can be looked at, not changed. */
  optionsDisabled?: boolean
  className?: string
}

/**
 * Focuses the selected reasoning level, else the first level. With `rows: 'any'` it falls back
 * to the column's first enabled option. False when nothing took focus.
 */
function focusEffort(
  root: RefObject<HTMLElement | null>,
  rows: 'levels' | 'any',
) {
  const column = root.current?.querySelector('[data-model-picker-effort]')
  const level =
    column?.querySelector<HTMLElement>(
      '[data-effort-level][aria-checked="true"]:not(:disabled)',
    ) ??
    column?.querySelector<HTMLElement>('[data-effort-level]:not(:disabled)')
  // No aria-checked here: an On switch is checked but is not where focus belongs.
  const row =
    level ??
    (rows === 'any'
      ? column?.querySelector<HTMLElement>('[data-effort-row]:not(:disabled)')
      : null)
  row?.focus({ preventScroll: true })
  row?.scrollIntoView({ block: 'nearest' })
  return row != null
}

export function DockedModelPicker({
  modelLabel,
  effortColumn,
  footer,
  details,
  optionsDisabled = false,
  className,
  ...picker
}: DockedModelPickerProps) {
  const look = usePickerLook()
  const { classes, Line } = LOOKS[look]
  const rootRef = useRef<HTMLDivElement>(null)
  /** The model just picked, until the chat has it: it may check it first. */
  const picked = useRef<ModelPick | null>(null)
  const { activeInstanceId, model } = picker
  useEffect(() => {
    const wanted = picked.current
    if (wanted?.instanceId !== activeInstanceId || wanted.model !== model)
      return
    picked.current = null
    focusEffort(rootRef, 'levels')
  }, [activeInstanceId, model])

  const content = (
    <ModelPickerContent
      {...picker}
      listFooter={
        effortColumn ? (
          picker.listFooter
        ) : (
          <>
            {picker.listFooter}
            {details}
          </>
        )
      }
      {...(effortColumn
        ? {
            docked: true,
            onFocusEffort: () => void focusEffort(rootRef, 'any'),
          }
        : {})}
      onInstanceModelChange={(instanceId, slug) => {
        const again = instanceId === activeInstanceId && slug === model
        picked.current = again ? null : { instanceId, model: slug }
        picker.onInstanceModelChange(instanceId, slug)
        if (again) focusEffort(rootRef, 'levels')
      }}
    />
  )
  if (!effortColumn) return content
  return (
    <DockedPickerContext value={{ modelLabel, disabled: optionsDisabled }}>
      <div
        ref={rootRef}
        data-model-picker-docked
        data-picker-look={look}
        // On by hand: a model still on its way no longer takes the focus along.
        onKeyDownCapture={() => {
          picked.current = null
        }}
        className={cn(
          'relative flex min-h-0 flex-col max-sm:overflow-y-auto max-sm:overscroll-contain',
          className,
        )}
      >
        {/* First, so that it lies under the rows. */}
        {Line ? <Line within={rootRef} /> : null}
        {/* One fixed height, so a model with more options never resizes the popup: eight
            levels fit, with a note under one. Short windows shrink it and keep the last line. */}
        <div
          className={cn(
            'relative flex min-h-0 max-sm:h-auto max-sm:shrink-0 max-sm:grow max-sm:flex-col',
            classes.body,
          )}
        >
          {content}
          {/* biome-ignore lint/a11y/noStaticElementInteractions: Left goes back from the radios and switches inside it */}
          <div
            data-model-picker-effort
            className={cn(
              'flex min-h-0 flex-col max-sm:w-full max-sm:shrink-0 sm:shrink-0',
              classes.effort,
            )}
            onKeyDown={(event) => {
              if (
                event.key !== 'ArrowLeft' ||
                event.altKey ||
                event.ctrlKey ||
                event.metaKey
              )
                return
              event.preventDefault()
              event.stopPropagation()
              picker.searchInputRef.current?.focus()
            }}
          >
            <fieldset disabled={optionsDisabled} className="contents">
              {effortColumn}
            </fieldset>
          </div>
        </div>
        {footer ? (
          <fieldset disabled={optionsDisabled} className="contents">
            {footer}
          </fieldset>
        ) : null}
        <div className="flex shrink-0 items-center in-data-[picker-look=t3]:border-t in-data-[picker-look=t3]:border-edge">
          {details}
          <LookChoice />
        </div>
      </div>
    </DockedPickerContext>
  )
}
