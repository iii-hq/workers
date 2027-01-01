import {
  Check,
  ChevronDown,
  ChevronRight,
  Lock,
  SlidersHorizontal,
} from '@iii-workers/icons'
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
      return 'text-attention'
    case 'install':
      return 'text-ink'
    default:
      return 'text-ink-faint'
  }
}

/** A harness a person can get ready: its row leads to where that is done. */
function canSetUp(entry: HarnessEntry): boolean {
  return entry.state === 'sign_in' || entry.state === 'install'
}

/**
 * The composer's Harness chip, first in its bar (chat harnesses M2): who
 * runs this conversation. Its menu lists the catalogue, iii first. On a
 * draft a ready row can be picked; on a started chat `switchBlock` decides
 * each row. A row that needs a sign-in or an install opens Settings ›
 * Harnesses, where that is done.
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
  const started = switchBlock !== undefined
  const canLeave = current.capabilities.switch_from
  const heading = started && canLeave ? 'Move this chat to' : 'Harness'
  // What choosing means, as it is true for the harness chosen now.
  const note = locked ? (
    <span className="flex items-center gap-1.5">
      <Lock aria-hidden className="size-4 shrink-0" />
      Fixed for this chat
    </span>
  ) : started ? (
    canLeave ? (
      'Between turns. The new agent gets the earlier messages as text.'
    ) : null
  ) : canLeave ? (
    'You can move the chat later, between turns.'
  ) : (
    'Fixed once the chat starts.'
  )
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
        const setUp = canSetUp(entry)
        const state = harnessStateLabel(entry, catalog.default)
        // A ready harness needs no word; one that isn't says why.
        const status = entry.state === 'ready' ? null : state
        const block = switchBlock && !active ? switchBlock(entry) : null
        const reason = !pickable ? entry.detail || null : block
        const line = reason ?? entry.description
        const off =
          locked ||
          (!setUp && (!pickable || (started && (active || block !== null))))
        return (
          <Pressable
            key={entry.id}
            aria-label={`${setUp ? `Set up ${entry.name} in Settings` : `Run this chat on ${entry.name}`} (${state})${reason ? `. ${reason}` : ''}`}
            aria-description={
              reason ? undefined : (entry.description ?? undefined)
            }
            aria-pressed={setUp && !active ? undefined : active}
            disabled={off}
            data-harness-row={entry.id}
            data-harness-state={entry.state}
            className={cn(
              'flex w-full shrink-0 items-center rounded-md text-left transition-colors duration-100 disabled:cursor-default',
              sheet
                ? 'min-h-14 gap-3.5 px-3 py-2'
                : 'min-h-11 gap-3 px-2.5 py-1.5',
              active
                ? 'bg-surface-selected hover:bg-surface-active'
                : 'hover:bg-surface-hover disabled:hover:bg-transparent',
              // The harness in use stays in full ink; one that can't take the
              // chat steps back, with its reason under the name.
              active ? 'disabled:opacity-100' : 'disabled:opacity-60',
            )}
            onClick={() => {
              if (setUp) {
                manageHarnesses()
                return
              }
              if (entry.id !== current.id) onChange(entry.id)
              setOpen(false)
            }}
          >
            <HarnessMark
              harness={entry}
              className={sheet ? 'size-5' : undefined}
            />
            <span className="flex min-w-0 flex-1 flex-col">
              <span
                className={cn(
                  'truncate text-ink',
                  sheet ? 'text-base leading-5.5' : 'text-sm leading-5',
                )}
              >
                {entry.name}
              </span>
              {line ? (
                <span
                  className={cn(
                    'truncate text-ink-faint',
                    sheet ? 'text-body leading-4.5' : 'text-xs leading-4',
                  )}
                >
                  {line}
                </span>
              ) : null}
            </span>
            {status ? (
              <span
                className={cn(
                  'shrink-0',
                  sheet ? 'text-sm' : 'text-xs',
                  stateClass(entry),
                )}
              >
                {status}
              </span>
            ) : null}
            {active ? (
              <>
                {started && sheet ? (
                  <span className="shrink-0 text-body text-ink-faint">
                    Runs this chat
                  </span>
                ) : null}
                <Check
                  aria-hidden
                  className={cn(
                    'shrink-0 text-ink',
                    sheet ? 'size-5' : 'size-4',
                  )}
                />
              </>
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
            heading={heading}
            description={note}
            closeLabel="Close harness picker"
            className="max-h-[min(82dvh,720px)]"
          >
            <div className="flex min-h-0 min-w-0 flex-1 flex-col px-2">
              {list}
              {/* The way to Settings stays under the list, like the folder
 sheet's Add folder. */}
              <div className="mt-1 shrink-0 border-t border-edge pt-1">
                <Pressable
                  onClick={manageHarnesses}
                  className="flex min-h-12 w-full items-center gap-3.5 rounded-md px-3 py-2 text-left text-base text-ink hover:bg-surface-hover"
                >
                  <SlidersHorizontal
                    aria-hidden
                    className="size-5 shrink-0 text-ink-faint"
                  />
                  <span className="min-w-0 flex-1">Manage harnesses</span>
                  <ChevronRight
                    aria-hidden
                    className="size-5 shrink-0 text-ink-faint"
                  />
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
        {/* The way to Settings sits beside the heading rather than in a
 footer row. */}
        <div className="flex shrink-0 items-start gap-2 pl-1.5">
          <span className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="text-sm font-medium text-ink">{heading}</span>
            {note ? (
              <span className="text-xs leading-4 text-ink-faint">{note}</span>
            ) : null}
          </span>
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
