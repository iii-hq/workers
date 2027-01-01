import { Check, ChevronDown, Settings2 } from '@iii-workers/icons'
import { useState } from 'react'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { ComposerPill } from '@/components/ui/ComposerPill'
import { Pressable } from '@/components/ui/Pressable'
import { useMediaQuery } from '@/hooks/use-media-query'
import {
  checkEngines,
  type EngineStatus,
  useEngineStatus,
} from '@/lib/engine-checks'
import { bootEngineId } from '@/lib/engine-storage'
import { type Carry, switchEngine } from '@/lib/engine-switch'
import { type EngineChoice, mayOpen } from '@/lib/engines'
import { cn } from '@/lib/utils'
import { openEnginesPage, useEngineChoices } from './EngineList'
import { MachineIcon } from './MachineIcon'

/** What a row says about an engine that isn't simply there. */
const STATE_WORDS: Partial<Record<EngineStatus['phase'], string>> = {
  checking: 'Checking…',
  insecure: 'Can’t be opened from here',
  unreachable: 'Not answering',
  closed: 'Closed the connection',
  refused: 'Sign-in refused',
  gone: 'Deleted in iii Cloud',
  broken: 'Failed',
}

function stateWord(status: EngineStatus | undefined): string | undefined {
  if (!status) return undefined
  return status.phase === 'down' ? status.label : STATE_WORDS[status.phase]
}

/**
 * "Run on", for a new chat: which engine it starts on, this one or another
 * from the list. Another one takes what is written along (`carry`), and this
 * tab goes with it. Only shown where there is a second one.
 *
 * After T3 Code's `BranchToolbarEnvironmentSelector`
 * (`apps/web/src/components/BranchToolbarEnvironmentSelector.tsx`).
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
export function RunOnPicker({
  carry,
  disabled,
}: {
  /** What is written so far, ready to go along. */
  carry: () => Carry
  disabled?: boolean
}) {
  const [open, setOpen] = useState(false)
  const statusOf = useEngineStatus()
  const sheet = useMediaQuery('(max-width: 767px)')
  const here = bootEngineId()
  const choices = useEngineChoices().filter(
    (choice) => !choice.saved?.off || choice.id === here,
  )
  const current = choices.find((choice) => choice.id === here)
  if (!current || choices.length < 2) return null

  const change = (next: boolean) => {
    setOpen(next)
    // One that is asked about before it is opened hears nothing before that.
    if (next) {
      void checkEngines(
        choices.filter(
          (choice) =>
            choice !== current && (!choice.saved || mayOpen(choice.saved)),
        ),
      )
    }
  }
  const pick = (choice: EngineChoice) => {
    setOpen(false)
    if (choice !== current) void switchEngine(choice, { carry: carry() })
  }
  const trigger = {
    'aria-label': `Run on: ${current.name}`,
    title: `Runs on ${current.name}`,
    disabled,
    'data-run-on': current.id,
  }
  const label = (
    <>
      <MachineIcon kind={current.icon} className="size-4 shrink-0" />
      <span className="composer-fold-label max-w-32 min-w-0 truncate">
        {current.name}
      </span>
      <ChevronDown aria-hidden className="size-4 shrink-0" />
    </>
  )
  const row = cn(
    'flex w-full items-center rounded-md text-left transition-colors duration-100',
    sheet ? 'min-h-11 gap-3 px-3 py-2' : 'min-h-9 gap-2.5 px-2.5 py-1.5',
  )
  const list = (
    <>
      <fieldset
        aria-label="Engines"
        className={cn(
          'flex min-h-0 min-w-0 flex-1 flex-col gap-0.5 overflow-y-auto overscroll-contain',
          !sheet && '-mx-1',
        )}
      >
        {choices.map((choice) => {
          const active = choice === current
          const word = active ? undefined : stateWord(statusOf(choice))
          return (
            <Pressable
              key={choice.id}
              aria-label={`Run on ${choice.name}${word ? ` (${word})` : ''}`}
              aria-pressed={active}
              data-run-on-row={choice.id}
              className={cn(
                row,
                active
                  ? 'bg-surface-selected hover:bg-surface-active'
                  : 'hover:bg-surface-hover',
              )}
              onClick={() => pick(choice)}
            >
              <MachineIcon
                kind={choice.icon}
                className="size-4 shrink-0 text-ink"
              />
              <span
                className={cn(
                  'min-w-0 flex-1 truncate text-ink',
                  sheet ? 'text-base' : 'text-sm leading-5',
                )}
              >
                {choice.name}
              </span>
              {word ? (
                <span className="shrink-0 text-xs text-ink-faint">{word}</span>
              ) : null}
              {active ? (
                <Check aria-hidden className="size-4 shrink-0 text-ink" />
              ) : null}
            </Pressable>
          )
        })}
      </fieldset>
      <p
        className={cn(
          'shrink-0 text-xs text-ink-faint',
          sheet ? 'px-3 py-2' : 'px-1.5 pt-1',
        )}
      >
        Your message and files go along, and the harness and model if it has
        them. The folder, agent, memory and permissions stay here.
      </p>
    </>
  )
  const manage = (
    <Pressable
      onClick={() => {
        setOpen(false)
        openEnginesPage()
      }}
      className={cn(row, 'text-ink hover:bg-surface-hover')}
    >
      <Settings2 aria-hidden className="size-4 shrink-0 text-ink-faint" />
      <span className={sheet ? 'text-base' : 'text-sm'}>Manage engines</span>
    </Pressable>
  )

  if (sheet) {
    return (
      <>
        <ComposerPill
          {...trigger}
          className="min-w-0"
          aria-haspopup="dialog"
          aria-expanded={open}
          onClick={() => change(!open)}
        >
          {label}
        </ComposerPill>
        <BottomSheet open={open} onOpenChange={change}>
          <BottomSheetContent
            heading="Run on"
            closeLabel="Close engine picker"
            className="max-h-[min(82dvh,720px)]"
          >
            <div className="flex min-h-0 min-w-0 flex-1 flex-col px-4">
              {list}
              <div className="mt-1 shrink-0 border-t border-border pt-1">
                {manage}
              </div>
            </div>
          </BottomSheetContent>
        </BottomSheet>
      </>
    )
  }
  return (
    <Popover open={open} onOpenChange={change}>
      <PopoverTrigger
        render={<ComposerPill className="min-w-0" />}
        {...trigger}
      >
        {label}
      </PopoverTrigger>
      <PopoverContent
        align="start"
        side="top"
        sideOffset={8}
        aria-label="Run on"
        className="max-h-[min(28rem,var(--available-height))] w-72 max-w-[calc(100vw-2rem)]"
      >
        <span className="shrink-0 pl-1.5 text-xs font-medium text-ink-faint">
          Run on
        </span>
        {list}
        <div className="-mx-1 shrink-0 border-t border-border pt-1">
          {manage}
        </div>
      </PopoverContent>
    </Popover>
  )
}
