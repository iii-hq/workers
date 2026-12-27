/**
 * The model picker: one button that names the harness, the model and its
 * options, and the popup to change them.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { Badge } from '@/components/shadcn/badge'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { useMediaQuery } from '@/hooks/use-media-query'
import { cn } from '@/lib/utils'
import { HarnessMark } from '../HarnessMark'
import { ComposerControl, type ComposerControlSize } from './ComposerControl'
import {
  DockedModelPicker,
  type DockedModelPickerProps,
} from './DockedModelPicker'
import type { ProviderInstanceId } from './lib/types'
import { lockBackgroundScroll } from './lockBackgroundScroll'
import { retainedModelWhileProviderLocked } from './ProviderModelPicker.logic'
import {
  getDisplayModelName,
  getTriggerDisplayModelName,
} from './providerIconUtils'
import { SteadyLabel, steadyAnchor } from './steady-anchor'
import type { ChosenModel } from './types'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

export interface ProviderModelPickerProps
  extends Omit<
    DockedModelPickerProps,
    'modelLabel' | 'searchInputRef' | 'onRequestClose' | 'className'
  > {
  size?: ComposerControlSize
  disabled?: boolean
  open?: boolean
  onOpenChange?: (open: boolean) => void
  triggerClassName?: string
  /** In place of the model's name, such as the choice that stores none. */
  triggerLabel?: string
  /** Says the model in a row too narrow for its name. */
  modelLogo?: ReactNode
  /** Shown after the model name inside the same trigger, such as the effort level. */
  triggerSuffix?: ReactNode
  /** Names the suffix for the tooltip and screen readers. */
  triggerDetail?: string | null
  /** The models that are asked together, in place of the one. */
  several?: ReadonlyArray<ChosenModel>
  /** Another number starts the list afresh, on `initialQuery`. */
  openedAt?: number
  /** Why the model is set for this chat; the picker still opens to look. */
  lockedReason?: string | null
}

export function ProviderModelPicker({
  size = 'sm',
  disabled = false,
  open,
  onOpenChange,
  triggerClassName,
  triggerLabel,
  modelLogo,
  triggerSuffix,
  triggerDetail,
  several,
  openedAt = 0,
  lockedReason,
  ...picker
}: ProviderModelPickerProps) {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(false)
  const isMenuOpen = open ?? uncontrolledOpen
  const searchInputRef = useRef<HTMLInputElement>(null)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const popupRef = useRef<HTMLDivElement | null>(null)
  // Each opening starts afresh, also one that catches the popup still closing.
  const [visit, setVisit] = useState(0)
  const [anchor, setAnchor] = useState(() => steadyAnchor(triggerRef))
  // Touch opens on the popup itself so the on-screen keyboard stays down until the search is tapped.
  const isCoarsePointer = useMediaQuery('(pointer: coarse)')

  // The popup focuses its search when it opens. Starting the list afresh while
  // it is open takes the focused field away, so the new one gets the focus.
  const shown = useRef({ openedAt, open: false })
  useEffect(() => {
    const again = shown.current.open && shown.current.openedAt !== openedAt
    shown.current = { openedAt, open: isMenuOpen }
    if (again && isMenuOpen)
      (isCoarsePointer ? popupRef : searchInputRef).current?.focus({
        preventScroll: true,
      })
  }, [openedAt, isMenuOpen, isCoarsePointer])

  const activeEntry =
    picker.instanceEntries.find(
      (entry) => entry.instanceId === picker.activeInstanceId,
    ) ?? null
  const selectedModel =
    picker.modelOptionsByInstance
      .get(picker.activeInstanceId)
      ?.find((option) => option.slug === picker.model) ??
    retainedModelWhileProviderLocked(activeEntry, picker.model)
  const names = several?.map(({ name }) => name)
  // As T3 Code has it: two by name, the rest by number.
  const severalLabel =
    names &&
    [
      ...names.slice(0, 2),
      ...(names.length > 2 ? [`${names.length - 2} more`] : []),
    ].join(', ')
  const title =
    triggerLabel ??
    severalLabel ??
    (selectedModel
      ? getTriggerDisplayModelName(selectedModel)
      : picker.model || 'Choose model')
  const unavailable =
    triggerLabel === undefined &&
    !several &&
    selectedModel?.isUnavailable === true
  const fullName =
    triggerLabel ??
    names?.join(', ') ??
    (selectedModel ? getDisplayModelName(selectedModel) : title)
  // One mark for each harness, however many of its models are asked.
  const marks = several
    ? [...new Map(several.map(({ entry }) => [entry.id, entry])).values()]
    : activeEntry
      ? [activeEntry.harness]
      : []
  const description = [
    `${fullName}${unavailable ? ' (Unavailable)' : ''}`,
    triggerDetail,
    several
      ? marks.map(({ name }) => name).join(', ')
      : activeEntry?.displayName,
    lockedReason,
  ].filter(Boolean)

  const setIsMenuOpen = (next: boolean) => {
    if (next && disabled) return
    if (next) {
      setAnchor(steadyAnchor(triggerRef))
      setVisit((count) => count + 1)
    }
    onOpenChange?.(next)
    if (open === undefined) setUncontrolledOpen(next)
  }
  const closing = { onRequestClose: () => setIsMenuOpen(false) }
  const { onAddProvider } = picker

  return (
    <Popover open={isMenuOpen && !disabled} onOpenChange={setIsMenuOpen}>
      <SteadyLabel
        anchor={anchor}
        label={JSON.stringify([
          activeEntry?.instanceId,
          title,
          triggerDetail,
          unavailable,
        ])}
      />
      <PopoverTrigger
        render={
          <ComposerControl
            ref={triggerRef}
            size={size}
            disabled={disabled}
            aria-label={`model: ${description.join(', ')}`}
            title={description.join(' · ')}
            data-model-picker-trigger={activeEntry?.instanceId}
            className={cn(
              'group/model-trigger min-w-0 shrink justify-between whitespace-nowrap',
              triggerClassName,
            )}
          />
        }
      >
        <span className="flex min-w-0 flex-1 items-center gap-1.5">
          {marks.length > 0 && triggerLabel === undefined ? (
            // Narrow composers show the model's logo in its place.
            <span data-model-picker-trigger-icon className="contents">
              {marks.slice(0, 3).map((harness) => (
                <HarnessMark
                  key={harness.id}
                  harness={harness}
                  className="mx-0! size-4"
                />
              ))}
            </span>
          ) : null}
          {modelLogo && triggerLabel === undefined ? (
            <span data-model-picker-name-logo className="hidden">
              {several ? (
                <span className="text-xs tabular-nums">×{several.length}</span>
              ) : (
                modelLogo
              )}
            </span>
          ) : null}
          {/* Long names such as "Fusion (Claude Opus 5.5 Medium + SWE-2 High)" would push the composer. */}
          <span
            data-model-picker-name
            className="max-w-56 min-w-0 flex-1 truncate"
          >
            {title}
          </span>
          {triggerSuffix}
          {unavailable ? (
            <Badge variant="outline" data-model-picker-unavailable>
              Unavailable
            </Badge>
          ) : null}
        </span>
      </PopoverTrigger>
      <PopoverContent
        aria-label="Choose model"
        ref={(popup: HTMLDivElement | null) => {
          popupRef.current = popup
          const unlock = lockBackgroundScroll(popup)
          return () => {
            popupRef.current = null
            unlock?.()
          }
        }}
        initialFocus={isCoarsePointer ? popupRef : searchInputRef}
        anchor={anchor}
        // The end the steady anchor holds.
        align="end"
        // The popup opens above the composer and slides over it when that space is short,
        // so a short window gets its full height instead of a sliver.
        side="top"
        sideOffset={6}
        collisionPadding={12}
        collisionAvoidance={{ side: 'shift', align: 'shift' }}
        flush
        className="w-auto max-sm:w-[calc(100vw-1.5rem)]"
      >
        <DockedModelPicker
          key={`${visit}/${openedAt}`}
          {...picker}
          {...closing}
          searchInputRef={searchInputRef}
          modelLabel={title}
          {...(onAddProvider
            ? {
                onAddProvider: () => {
                  setIsMenuOpen(false)
                  onAddProvider()
                },
              }
            : {})}
          onInstanceModelChange={(
            instanceId: ProviderInstanceId,
            slug: string,
          ) => {
            picker.onInstanceModelChange(instanceId, slug)
            // Beside an effort column the popup stays open for the levels.
            if (!picker.effortColumn) setIsMenuOpen(false)
          }}
          className="max-h-(--available-height) max-w-(--available-width)"
        />
      </PopoverContent>
    </Popover>
  )
}
