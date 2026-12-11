import { Check, ChevronDown, Lock, SlidersHorizontal } from '@iii-workers/icons'
import { useState } from 'react'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { ComposerPill } from '@/components/ui/ComposerPill'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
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

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next)
        if (next) onOpen?.()
      }}
    >
      {/* The same pill language as the model picker beside it: mark, name,
 chevron. */}
      <PopoverTrigger
        render={<ComposerPill className="shrink-0" />}
        aria-label={`Harness: ${current.name}`}
        title={locked ? `${current.name} runs this chat` : current.name}
        disabled={disabled}
        data-harness-trigger={current.id}
      >
        <HarnessMark harnessId={current.id} name={current.name} />
        <span className="max-w-32 truncate">{current.name}</span>
        <ChevronDown aria-hidden className="size-4 shrink-0" />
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
          {locked ? (
            <span className="flex items-center gap-1 text-xs text-ink-faint">
              <Lock aria-hidden className="size-4 shrink-0" />
              Fixed for this chat
            </span>
          ) : null}
          <IconButton
            label="Manage harnesses"
            size="xs"
            onClick={() => {
              setOpen(false)
              openGeneralSettingsRow([GENERAL_ANCHOR.harnesses])
            }}
          >
            <SlidersHorizontal aria-hidden className="size-4" />
          </IconButton>
        </div>
        <fieldset
          className="-mx-1 flex min-h-0 min-w-0 flex-1 flex-col gap-0.5 overflow-y-auto overscroll-contain"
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
                  'flex min-h-9 w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left transition-colors duration-100 disabled:cursor-default',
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
                  <HarnessMark harnessId={entry.id} name={entry.name} />
                </span>
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-sm leading-5 text-ink">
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
      </PopoverContent>
    </Popover>
  )
}
