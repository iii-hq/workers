/**
 * The model picker: one button that names the harness, the model and its
 * options, and the popup to change them.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import {
  type ComponentProps,
  type ReactNode,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { Badge } from '@/components/shadcn/badge'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { useMediaQuery } from '@/hooks/use-media-query'
import { useLookFrame } from '@/lib/model-picker-look'
import { cn } from '@/lib/utils'
import { HarnessMark } from '../HarnessMark'
import { ComposerControl, type ComposerControlSize } from './ComposerControl'
import type { DockedModelPickerProps } from './DockedModelPicker'
import type { PickerMemory } from './lib/picker-props'
import type { ProviderInstanceId } from './lib/types'
import { lockBackgroundScroll } from './lockBackgroundScroll'
import {
  DockedModelPicker,
  loadOpenedParts,
  useOpenedParts,
} from './opened-parts'
import { retainedModelWhileProviderLocked } from './ProviderModelPicker.logic'
import {
  getDisplayModelName,
  getTriggerDisplayModelName,
} from './providerIconUtils'
import { SteadyLabel, steadyAnchor } from './steady-anchor'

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
  const { sheet } = useLookFrame()
  const isLoaded = useOpenedParts(isMenuOpen && !disabled)
  const isShown = isMenuOpen && !disabled && isLoaded
  // Another style, or a phone that was turned, draws it in another frame.
  // Each opening has its own, also one by a command.
  const opening = `${visit}/${openedAt}`
  const memory = useMemo(
    () => ({ of: opening, current: null as PickerMemory | null }),
    [opening],
  )
  const isSheet = sheet !== undefined
  const wasSheet = useRef(isSheet)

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
  const title =
    triggerLabel ??
    (selectedModel
      ? getTriggerDisplayModelName(selectedModel)
      : picker.model || 'Choose model')
  const unavailable =
    triggerLabel === undefined && selectedModel?.isUnavailable === true
  const fullName =
    triggerLabel ?? (selectedModel ? getDisplayModelName(selectedModel) : title)
  const description = [
    `${fullName}${unavailable ? ' (Unavailable)' : ''}`,
    triggerDetail,
    activeEntry?.displayName,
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
  // biome-ignore lint/correctness/useExhaustiveDependencies: only when the frame changes
  useEffect(() => {
    if (wasSheet.current === isSheet) return
    wasSheet.current = isSheet
    // Turned, another toolbar may be the one that is seen.
    if (!triggerRef.current?.getClientRects().length) setIsMenuOpen(false)
  }, [isSheet])
  const closing = { onRequestClose: () => setIsMenuOpen(false) }
  const { onAddProvider } = picker

  const label = (
    <span className="flex min-w-0 flex-1 items-center gap-1.5">
      {activeEntry && triggerLabel === undefined ? (
        // Narrow composers show the model's logo in its place.
        <span data-model-picker-trigger-icon className="contents">
          <HarnessMark harness={activeEntry.harness} className="mx-0! size-4" />
        </span>
      ) : null}
      {modelLogo && triggerLabel === undefined ? (
        <span data-model-picker-name-logo className="hidden">
          {modelLogo}
        </span>
      ) : null}
      {/* Long names such as "Fusion (Claude Opus 5.5 Medium + SWE-2 High)" would push the composer. */}
      <span
        data-model-picker-name
        className="max-w-56 min-w-0 flex-1 truncate text-left"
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
  )
  const buttonOf = (more: Partial<ComponentProps<typeof ComposerControl>>) => (
    <ComposerControl
      ref={triggerRef}
      size={size}
      disabled={disabled}
      aria-label={`model: ${description.join(', ')}`}
      title={description.join(' · ')}
      onPointerEnter={loadOpenedParts}
      onFocus={loadOpenedParts}
      data-model-picker-trigger={activeEntry?.instanceId}
      className={cn(
        'group/model-trigger min-w-0 shrink justify-between whitespace-nowrap',
        triggerClassName,
      )}
      {...more}
    />
  )
  const inside = (
    <DockedModelPicker
      key={opening}
      {...picker}
      {...closing}
      memory={memory}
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
      onInstanceModelChange={(instanceId: ProviderInstanceId, slug: string) => {
        picker.onInstanceModelChange(instanceId, slug)
        // Beside an effort column the popup stays open for the levels.
        if (!picker.effortColumn) setIsMenuOpen(false)
      }}
      className={
        isSheet
          ? 'flex-1'
          : 'max-h-(--available-height) max-w-(--available-width)'
      }
    />
  )

  if (isSheet)
    return (
      <>
        {buttonOf({
          'aria-haspopup': 'dialog',
          'aria-expanded': isShown,
          onClick: () => setIsMenuOpen(true),
          children: label,
        })}
        <BottomSheet open={isShown} onOpenChange={setIsMenuOpen}>
          <BottomSheetContent
            heading={sheet}
            closeLabel="Close model picker"
            returnFocusTo={triggerRef}
            className="h-[min(82dvh,720px)]"
          >
            {inside}
          </BottomSheetContent>
        </BottomSheet>
      </>
    )

  return (
    <Popover open={isShown} onOpenChange={setIsMenuOpen}>
      <SteadyLabel
        anchor={anchor}
        label={JSON.stringify([
          activeEntry?.instanceId,
          title,
          triggerDetail,
          unavailable,
        ])}
      />
      <PopoverTrigger render={buttonOf({})}>{label}</PopoverTrigger>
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
        {inside}
      </PopoverContent>
    </Popover>
  )
}
