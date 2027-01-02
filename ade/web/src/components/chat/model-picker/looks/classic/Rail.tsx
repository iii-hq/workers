import { Toolbar } from '@base-ui/react/toolbar'
import { Plus } from '@iii-workers/icons'
import type { ReactElement } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { cn } from '@/lib/utils'
import { HarnessMark } from '../../../HarnessMark'
import { isProviderInstancePickerReady } from '../../lib/instances'
import type { Picker } from '../../use-picker'
import { describeUnavailableInstance } from '../describe-unavailable'

const ITEM =
  'flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-md text-ink outline-none hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 pointer-coarse:h-11'

function Named({ name, children }: { name: string; children: ReactElement }) {
  return (
    <Tooltip>
      <TooltipTrigger render={children} />
      <TooltipContent side="left" sideOffset={8} align="center">
        {name}
      </TooltipContent>
    </Tooltip>
  )
}

/** What the thin column lists: who can run the chat. Another list goes in here. */
export function itemsOf(harnesses: NonNullable<Picker['harnesses']>) {
  return harnesses.instanceEntries.map((entry) => {
    const { instanceId, displayName } = entry
    const isReady = isProviderInstancePickerReady(entry)
    const isLocked = harnesses.disabledInstanceIds.has(instanceId)
    return {
      id: instanceId,
      title: displayName,
      /** What it is called for who can't see it, or why it can't be opened. */
      name: !isReady
        ? describeUnavailableInstance(entry)
        : isLocked
          ? harnesses.getDisabledInstanceTooltip(entry)
          : displayName,
      mark: <HarnessMark harness={entry.harness} className="size-5" />,
      isOff:
        isLocked ||
        (!isReady &&
          !harnesses.selectableUnavailableInstanceIds.has(instanceId)),
    }
  })
}

export function Rail({
  harnesses,
}: {
  harnesses: NonNullable<Picker['harnesses']>
}) {
  return (
    <Toolbar.Root
      data-model-picker-sidebar="true"
      aria-label="Harnesses"
      orientation="vertical"
      className="absolute inset-y-0 left-0 flex w-11 flex-col items-center border-r border-edge py-1.5"
      onKeyDown={(event) => {
        if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)
          return
        if (event.key !== 'ArrowRight') return
        event.preventDefault()
        harnesses.onFocusSearch()
      }}
    >
      <div className="flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto overscroll-contain [scrollbar-width:none]">
        {itemsOf(harnesses).map((item) => {
          const isOpen = harnesses.selectedInstanceId === item.id
          const button = (
            <Toolbar.Button
              type="button"
              aria-label={item.name}
              aria-pressed={isOpen}
              disabled={item.isOff}
              focusableWhenDisabled={!item.isOff}
              onClick={() => {
                if (!item.isOff) harnesses.onSelectInstance(item.id)
              }}
              className={cn(
                ITEM,
                isOpen && 'bg-surface-selected hover:bg-surface-selected',
                item.isOff &&
                  'cursor-not-allowed opacity-30 hover:bg-transparent hover:opacity-30',
              )}
            >
              {item.mark}
            </Toolbar.Button>
          )
          return (
            <div key={item.id} data-model-picker-provider={item.id}>
              <Named name={item.name}>
                {item.isOff ? <span className="block">{button}</span> : button}
              </Named>
            </div>
          )
        })}
      </div>
      {harnesses.onAddProvider ? (
        <Named name="Add provider">
          <Toolbar.Button
            type="button"
            aria-label="Add provider"
            onClick={harnesses.onAddProvider}
            className={cn(ITEM, 'text-ink-faint hover:text-ink')}
          >
            <Plus aria-hidden className="size-5" />
          </Toolbar.Button>
        </Named>
      ) : null}
    </Toolbar.Root>
  )
}
