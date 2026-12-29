/**
 * The picker's first column: the starred models, then every harness.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Toolbar } from '@base-ui/react/toolbar'
import { Plus as PlusIcon, Star as StarIcon } from '@iii-workers/icons'
import { memo } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { cn } from '@/lib/utils'
import { HarnessMark } from '../HarnessMark'
import {
  isProviderInstancePickerReady,
  type ProviderInstanceEntry,
} from './lib/instances'
import { FAVORITES_TAB, type PickerTab } from './lib/picker-rows'
import type { ProviderInstanceId } from './lib/types'
import { PickerHeading } from './PickerHeading'
import { STAR_OUTLINE } from './ModelListRow'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

function describeUnavailableInstance(entry: ProviderInstanceEntry): string {
  const label = entry.displayName
  // An unavailable instance (a driver this build lacks or the policy leaves out) says why instead.
  if ((!entry.enabled && entry.isAvailable) || entry.status === 'disabled') {
    return `${label}: Disabled in settings.`
  }
  if (entry.status === 'ready' && entry.isAvailable) {
    return label
  }
  const message = entry.snapshot.message?.trim()
  if (message) {
    return entry.status === 'error'
      ? `${label}: Unavailable. ${message}`
      : entry.status === 'warning'
        ? `${label}: Limited. ${message}`
        : `${label}: Not ready. ${message}`
  }
  return entry.status === 'error'
    ? `${label}: Unavailable.`
    : entry.status === 'warning'
      ? `${label}: Limited.`
      : `${label}: Not ready.`
}

const PICKER_TOOLTIP_SIDE = 'left' as const
const PICKER_TOOLTIP_SIDE_OFFSET = 8
const RAIL_BUTTON_CLASS_NAME =
  'flex h-8 w-full cursor-pointer items-center gap-2 rounded-sm px-2 text-left text-sm text-ink/75 outline-none hover:text-ink focus-visible:bg-ink/8 focus-visible:text-ink aria-pressed:text-ink pointer-coarse:h-11'

/** The name beside its logo; the line starts behind it. */
function RailName({ children }: { children: string }) {
  return (
    <span dir="auto" data-line-end className="min-w-0 truncate">
      {children}
    </span>
  )
}

const ModelPickerSidebarItem = memo(function ModelPickerSidebarItem(props: {
  entry: ProviderInstanceEntry
  /** The chat's own: the line starts at it. */
  chosen: boolean
  selected: boolean
  disabledInstanceIds: ReadonlySet<ProviderInstanceId> | undefined
  selectableUnavailableInstanceIds: ReadonlySet<ProviderInstanceId> | undefined
  getDisabledInstanceTooltip:
    | ((entry: ProviderInstanceEntry) => string)
    | undefined
  onSelectInstance: (instanceId: PickerTab) => void
}) {
  const isUnavailable = !isProviderInstancePickerReady(props.entry)
  const isContextDisabled =
    props.disabledInstanceIds?.has(props.entry.instanceId) ?? false
  const unavailableSelectionIsReachable =
    props.selectableUnavailableInstanceIds?.has(props.entry.instanceId) ?? false
  const isDisabled =
    (isUnavailable && !unavailableSelectionIsReachable) || isContextDisabled
  const tooltip = isUnavailable
    ? describeUnavailableInstance(props.entry)
    : isContextDisabled
      ? (props.getDisabledInstanceTooltip?.(props.entry) ??
        props.entry.displayName)
      : props.entry.displayName

  const button = (
    <Toolbar.Button
      className={cn(
        RAIL_BUTTON_CLASS_NAME,
        props.chosen && 'font-medium text-ink',
        isDisabled &&
          'cursor-not-allowed text-ink-disabled hover:text-ink-disabled *:first:opacity-50',
      )}
      onClick={() =>
        !isDisabled && props.onSelectInstance(props.entry.instanceId)
      }
      disabled={isDisabled}
      focusableWhenDisabled={!isDisabled}
      aria-pressed={props.selected}
      type="button"
      aria-label={
        isUnavailable || isContextDisabled ? tooltip : props.entry.displayName
      }
    >
      <HarnessMark harness={props.entry.harness} className="size-4 shrink-0" />
      <RailName>{props.entry.displayName}</RailName>
    </Toolbar.Button>
  )

  const trigger = isDisabled ? (
    <span className="relative block w-full">{button}</span>
  ) : (
    button
  )

  const row = {
    className: 'relative w-full',
    'data-model-picker-provider': props.entry.instanceId,
    'data-line-harness': props.chosen ? 'set' : 'other',
  }
  // The name stands there already: only a reason needs saying.
  if (tooltip === props.entry.displayName) return <div {...row}>{button}</div>
  return (
    <div {...row}>
      <Tooltip>
        <TooltipTrigger render={trigger} />
        <TooltipContent
          side={PICKER_TOOLTIP_SIDE}
          sideOffset={PICKER_TOOLTIP_SIDE_OFFSET}
          align="center"
        >
          {tooltip}
        </TooltipContent>
      </Tooltip>
    </div>
  )
})

export const ModelPickerSidebar = memo(function ModelPickerSidebar(props: {
  /** None is open while a search goes over all of them. */
  selectedInstanceId: PickerTab | null
  /** The chat's own. */
  chosenInstanceId?: ProviderInstanceId
  onSelectInstance: (instanceId: PickerTab) => void
  onFocusSearch: () => void
  instanceEntries: ReadonlyArray<ProviderInstanceEntry>
  showFavorites?: boolean
  disabledInstanceIds?: ReadonlySet<ProviderInstanceId>
  selectableUnavailableInstanceIds?: ReadonlySet<ProviderInstanceId>
  getDisabledInstanceTooltip?: (entry: ProviderInstanceEntry) => string
  /** Pins an Add provider action under the scrolling provider list. */
  onAddProvider?: () => void
}) {
  const showFavorites = props.showFavorites ?? true
  return (
    <Toolbar.Root
      className="flex max-w-36 shrink-0 flex-col overflow-hidden pb-2 pl-2 max-sm:w-34"
      data-model-picker-sidebar="true"
      aria-label={'Harnesses'}
      orientation="vertical"
      onKeyDown={(event) => {
        if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)
          return
        if (event.key === 'ArrowRight') {
          event.preventDefault()
          props.onFocusSearch()
          return
        }
      }}
    >
      <PickerHeading>Harness</PickerHeading>
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain max-sm:overscroll-auto [-ms-overflow-style:none] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
        <div className="flex min-h-full flex-col gap-0.5">
          {showFavorites ? (
            <div
              className="relative mb-2 w-full"
              data-model-picker-provider={FAVORITES_TAB}
            >
              <Toolbar.Button
                className={RAIL_BUTTON_CLASS_NAME}
                onClick={() => props.onSelectInstance(FAVORITES_TAB)}
                type="button"
                aria-label="Starred"
                aria-pressed={props.selectedInstanceId === FAVORITES_TAB}
              >
                <StarIcon
                  className={cn(
                    'size-4 shrink-0',
                    props.selectedInstanceId !== FAVORITES_TAB &&
                      STAR_OUTLINE,
                  )}
                  aria-hidden
                />
                <RailName>Starred</RailName>
              </Toolbar.Button>
            </div>
          ) : null}

          {props.instanceEntries.map((entry) => (
            <ModelPickerSidebarItem
              key={entry.instanceId}
              entry={entry}
              chosen={props.chosenInstanceId === entry.instanceId}
              selected={props.selectedInstanceId === entry.instanceId}
              disabledInstanceIds={props.disabledInstanceIds}
              selectableUnavailableInstanceIds={
                props.selectableUnavailableInstanceIds
              }
              getDisabledInstanceTooltip={props.getDisabledInstanceTooltip}
              onSelectInstance={props.onSelectInstance}
            />
          ))}
        </div>
      </div>
      {props.onAddProvider ? (
        <Toolbar.Button
          className={cn(RAIL_BUTTON_CLASS_NAME, 'shrink-0')}
          onClick={props.onAddProvider}
          type="button"
        >
          <PlusIcon className="size-4 shrink-0" aria-hidden />
          <RailName>Add provider</RailName>
        </Toolbar.Button>
      ) : null}
    </Toolbar.Root>
  )
})
