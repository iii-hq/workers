import { Check, ChevronDown, Lock, SlidersHorizontal } from 'lucide-react'
import { useState } from 'react'
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { ComposerPill } from '@/components/ui/ComposerPill'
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
  /**
   * A started chat: why a row can't take it, or null (`harness::switch`
   * between turns).
   */
  switchBlock?: (entry: HarnessEntry) => string | null
  onChange: (harness: string) => void
  /** The menu opened: read the catalogue again. */
  onOpen?: () => void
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
  switchBlock,
  onChange,
  onOpen,
}: HarnessPickerProps) {
  const [open, setOpen] = useState(false)
  const current = harnessEntry(catalog, value)
  const defaultName = harnessEntry(catalog, catalog.default).name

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
        className="max-h-[min(32rem,var(--available-height))] w-[26rem] max-w-[calc(100vw-2rem)]"
      >
        <div className="flex shrink-0 flex-col gap-0.5 px-1.5 pt-0.5">
          <div className="flex items-center justify-between gap-3">
            <PopoverTitle>Harness</PopoverTitle>
            {locked ? (
              <span className="flex min-w-0 items-center gap-1.5 text-xs text-ink-faint">
                <Lock aria-hidden className="size-4 shrink-0" />
                <span className="truncate">Fixed for this chat</span>
              </span>
            ) : null}
          </div>
          <p className="text-xs leading-5 text-pretty text-ink-faint">
            Runs the agent loop, its tools and its sign-in.
          </p>
        </div>
        <div className="-mx-1 min-h-0 flex-1 overflow-y-auto overscroll-contain">
          <p className="px-2.5 pt-1 pb-1 text-xs font-medium text-ink-faint">
            On this engine
          </p>
          <fieldset
            className="flex min-w-0 flex-col gap-0.5"
            aria-label="Harnesses"
          >
            {catalog.harnesses.map((entry) => {
              const active = entry.id === current.id
              const pickable = harnessPickable(entry)
              const state = harnessStateLabel(entry, catalog.default)
              const reason = switchBlock && !active ? switchBlock(entry) : null
              const shown = !pickable ? entry.detail : reason
              return (
                <button
                  key={entry.id}
                  type="button"
                  aria-label={`Run this chat on ${entry.name} (${state})${shown ? `. ${shown}` : ''}`}
                  aria-pressed={active}
                  disabled={
                    locked ||
                    !pickable ||
                    (switchBlock !== undefined && (active || reason !== null))
                  }
                  data-harness-row={entry.id}
                  data-harness-state={entry.state}
                  className={cn(
                    'flex w-full items-start gap-3 rounded-md px-2.5 py-2 text-left transition-colors duration-100 focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:cursor-default',
                    active
                      ? 'bg-surface-hover'
                      : 'hover:bg-surface-hover/60 disabled:hover:bg-transparent',
                    entry.state === 'soon' && 'opacity-60',
                  )}
                  onClick={() => {
                    if (entry.id !== current.id) onChange(entry.id)
                    setOpen(false)
                  }}
                >
                  <span
                    aria-hidden
                    className="flex size-7 shrink-0 items-center justify-center rounded-lg bg-surface-selected text-ink"
                  >
                    <HarnessMark harnessId={entry.id} name={entry.name} />
                  </span>
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="flex min-w-0 items-baseline gap-2">
                      <span className="truncate text-sm leading-5 font-medium text-ink">
                        {entry.name}
                      </span>
                      <span className="truncate font-mono text-meta text-ink-faint">
                        {entry.worker}
                      </span>
                    </span>
                    {entry.description ? (
                      <span className="line-clamp-2 text-xs leading-5 text-pretty text-ink-faint">
                        {entry.description}
                      </span>
                    ) : null}
                    {shown ? (
                      <span className="text-xs leading-5 text-pretty text-ink">
                        {shown}
                      </span>
                    ) : null}
                  </span>
                  <span className="flex h-5 shrink-0 items-center gap-1.5">
                    <span className={cn('text-xs', stateClass(entry))}>
                      {state}
                    </span>
                    {active ? (
                      <Check aria-hidden className="size-4 text-ink" />
                    ) : null}
                  </span>
                </button>
              )
            })}
          </fieldset>
          <div aria-hidden className="mx-1 my-1.5 h-px bg-border" />
          <button
            type="button"
            className="flex w-full items-center gap-2 rounded-md px-2.5 py-2 text-left text-sm text-ink hover:bg-surface-hover/60 focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none"
            onClick={() => {
              setOpen(false)
              openGeneralSettingsRow([GENERAL_ANCHOR.harnesses])
            }}
          >
            <SlidersHorizontal aria-hidden className="size-4 shrink-0" />
            <span className="flex-1">Manage harnesses</span>
            <span className="text-xs text-ink-faint">
              Default for new chats: {defaultName}
            </span>
          </button>
        </div>
      </PopoverContent>
    </Popover>
  )
}
