import { Check, ChevronDown, Lock, SlidersHorizontal } from '@iii-workers/icons'
import { useState } from 'react'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { ComposerPill } from '@/components/ui/ComposerPill'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { useMediaQuery } from '@/hooks/use-media-query'
import {
  type HarnessCatalog,
  type HarnessEntry,
  harnessEntry,
  harnessPickable,
  harnessStateLabel,
} from '@/lib/harnesses'
import { cn } from '@/lib/utils'
import { GENERAL_ANCHOR } from '@/pages/Configuration/lib/general-settings-index'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'
import { HarnessMark } from './HarnessMark'

export interface HarnessPickerProps {
  catalog: HarnessCatalog
  /** The conversation's harness. */
  value: string
  /** A draft busy with its first send: every row is disabled. */
  locked: boolean
  disabled?: boolean
  onChange: (harness: string) => void
  /** The menu opened: read the catalogue again. */
  onOpen?: () => void
  /**
   * A started chat: why a row can't take it, or null (`harness::switch`
   * between turns).
   */
  switchBlock?: (entry: HarnessEntry) => string | null
}

function stateClass(entry: HarnessEntry): string {
  switch (entry.state) {
    case 'sign_in':
      return 'text-warn'
    case 'install':
      return 'text-ink'
    default:
      return 'text-ink-faint'
  }
}

/**
 * The composer's Harness chip, first in its bar (chat harnesses M2): who
 * runs this conversation. Its menu lists the catalogue, iii first. On a
 * draft a ready row can be picked; on a started chat `switchBlock` decides
 * each row.
 */
export function HarnessPicker({
  catalog,
  value,
  locked,
  disabled,
  onChange,
  onOpen,
  switchBlock,
}: HarnessPickerProps) {
  const [open, setOpen] = useState(false)
  const current = harnessEntry(catalog, value)

  const sheet = useMediaQuery('(max-width: 767px)')
  const handleOpenChange = (next: boolean) => {
    setOpen(next)
    if (next) onOpen?.()
  }
  const triggerProps = {
    'aria-label': `Harness: ${current.name}`,
    title: locked ? `${current.name} runs this chat` : current.name,
    disabled,
    'data-harness-trigger': current.id,
  }
  const triggerContent = (
    <>
      <HarnessMark harness={current} />
      <span className="composer-fold-label max-w-32 truncate">
        {current.name}
      </span>
      <ChevronDown aria-hidden className="size-4 shrink-0" />
    </>
  )
  const manageHarnesses = () => {
    setOpen(false)
    openGeneralSettingsRow([GENERAL_ANCHOR.harnesses])
  }
  const lockedNote = locked ? (
    <span className="flex items-center gap-1 text-xs text-ink-faint">
      <Lock aria-hidden className="size-4 shrink-0" />
      Fixed for this chat
    </span>
  ) : null
  const list = (
    <fieldset
      className={cn(
        'flex min-h-0 min-w-0 flex-1 flex-col gap-0.5 overflow-y-auto overscroll-contain',
        !sheet && '-mx-1',
      )}
      aria-label="Harnesses"
    >
      {catalog.harnesses.map((entry) => {
        const active = entry.id === current.id
        const pickable = harnessPickable(entry)
        const state = harnessStateLabel(entry, catalog.default)
        // A ready harness needs no word; one that isn't says why.
        const status = entry.state === 'ready' ? null : state
        const block = switchBlock && !active ? switchBlock(entry) : null
        const reason = !pickable ? entry.detail || null : block
        return (
          <Pressable
            key={entry.id}
            aria-label={`Run this chat on ${entry.name} (${state})${reason ? `. ${reason}` : ''}`}
            aria-description={
              reason ? undefined : (entry.description ?? undefined)
            }
            aria-pressed={active}
            disabled={
              locked ||
              !pickable ||
              (switchBlock !== undefined && (active || block !== null))
            }
            data-harness-row={entry.id}
            data-harness-state={entry.state}
            className={cn(
              // A locked or unpickable row stays legible: only `soon` dims.
              'flex w-full items-center rounded-md text-left transition-colors duration-100 disabled:cursor-default',
              sheet
                ? 'min-h-11 gap-3 px-3 py-2'
                : 'min-h-9 gap-2.5 px-2.5 py-1.5',
              active
                ? 'bg-surface-selected hover:bg-surface-active'
                : 'hover:bg-surface-hover disabled:hover:bg-transparent',
              entry.state === 'soon'
                ? 'opacity-60 disabled:opacity-60'
                : 'disabled:opacity-100',
            )}
            onClick={() => {
              if (entry.id !== current.id) onChange(entry.id)
              setOpen(false)
            }}
          >
            <span
              aria-hidden
              className="flex size-4 shrink-0 items-center justify-center text-ink"
            >
              <HarnessMark harness={entry} />
            </span>
            <span className="flex min-w-0 flex-1 flex-col">
              <span
                className={cn(
                  'truncate text-ink',
                  sheet ? 'text-base' : 'text-sm leading-5',
                )}
              >
                {entry.name}
              </span>
              {reason ? (
                <span className="truncate text-xs leading-4 text-ink-faint">
                  {reason}
                </span>
              ) : null}
            </span>
            {status ? (
              <span className={cn('shrink-0 text-xs', stateClass(entry))}>
                {status}
              </span>
            ) : null}
            {active ? (
              <Check aria-hidden className="size-4 shrink-0 text-ink" />
            ) : null}
          </Pressable>
        )
      })}
    </fieldset>
  )

  if (sheet) {
    // A phone gets a bottom sheet, like the model and folder pickers.
    return (
      <>
        <ComposerPill
          {...triggerProps}
          className="shrink-0"
          aria-haspopup="dialog"
          aria-expanded={open}
          onClick={() => handleOpenChange(!open)}
        >
          {triggerContent}
        </ComposerPill>
        <BottomSheet open={open} onOpenChange={handleOpenChange}>
          <BottomSheetContent
            heading="Harness"
            closeLabel="Close harness picker"
            className="max-h-[min(82dvh,720px)]"
          >
            <div className="flex min-h-0 min-w-0 flex-1 flex-col px-4">
              {lockedNote ? (
                <div className="px-3 pb-2">{lockedNote}</div>
              ) : null}
              {list}
              {/* The way to Settings stays under the list, like the folder
 sheet's Add folder. */}
              <div className="mt-1 shrink-0 border-t border-border pt-1">
                <Pressable
                  onClick={manageHarnesses}
                  className="flex min-h-11 w-full items-center gap-3 rounded-md px-3 py-2 text-left text-base font-medium text-ink hover:bg-surface-hover"
                >
                  <SlidersHorizontal
                    aria-hidden
                    className="size-4 shrink-0 text-ink-faint"
                  />
                  Manage harnesses
                </Pressable>
              </div>
            </div>
          </BottomSheetContent>
        </BottomSheet>
      </>
    )
  }

  return (
    <Popover open={open} onOpenChange={handleOpenChange}>
      {/* The same pill language as the model picker beside it: mark, name,
 chevron. */}
      <PopoverTrigger
        render={<ComposerPill className="shrink-0" />}
        {...triggerProps}
      >
        {triggerContent}
      </PopoverTrigger>
      <PopoverContent
        align="start"
        side="top"
        sideOffset={8}
        aria-label="Harness"
        className="max-h-[min(28rem,var(--available-height))] w-80 max-w-[calc(100vw-2rem)]"
      >
        {/* A heading like the folder picker's, with the way to Settings
 beside it rather than a footer row. */}
        <div className="flex shrink-0 items-center gap-2 pl-1.5">
          <span className="flex-1 text-xs font-medium text-ink-faint">
            Harness
          </span>
          {lockedNote}
          <IconButton
            label="Manage harnesses"
            size="xs"
            onClick={manageHarnesses}
          >
            <SlidersHorizontal aria-hidden className="size-4" />
          </IconButton>
        </div>
        {list}
      </PopoverContent>
    </Popover>
  )
}
