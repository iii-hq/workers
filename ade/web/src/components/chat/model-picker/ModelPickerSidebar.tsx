/**
 * The picker's left rail: the favorites, then every harness.
 *
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { Toolbar } from '@base-ui/react/toolbar'
import { Plus as PlusIcon, Star as StarIcon } from '@iii-workers/icons'
import {
  type CSSProperties,
  type Dispatch,
  memo,
  type SetStateAction,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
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
  'relative isolate flex w-full cursor-pointer aspect-square items-center justify-center rounded-md transition-colors hover:bg-foreground/10 focus-visible:bg-foreground/10 focus-visible:outline-none'

const ModelPickerSidebarItem = memo(function ModelPickerSidebarItem(props: {
  entry: ProviderInstanceEntry
  instanceEntries: ReadonlyArray<ProviderInstanceEntry>
  selected: boolean
  hovered: boolean
  disabledInstanceIds: ReadonlySet<ProviderInstanceId> | undefined
  selectableUnavailableInstanceIds: ReadonlySet<ProviderInstanceId> | undefined
  getDisabledInstanceTooltip:
    | ((entry: ProviderInstanceEntry) => string)
    | undefined
  onSelectInstance: (instanceId: PickerTab) => void
  setHoveredInstanceId: Dispatch<SetStateAction<ProviderInstanceId | null>>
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
        isDisabled && 'opacity-50 cursor-not-allowed hover:bg-transparent',
      )}
      onClick={() =>
        !isDisabled && props.onSelectInstance(props.entry.instanceId)
      }
      onMouseEnter={() => props.setHoveredInstanceId(props.entry.instanceId)}
      onMouseLeave={() =>
        props.setHoveredInstanceId((current) =>
          current === props.entry.instanceId ? null : current,
        )
      }
      onFocus={() => props.setHoveredInstanceId(props.entry.instanceId)}
      onBlur={() =>
        props.setHoveredInstanceId((current) =>
          current === props.entry.instanceId ? null : current,
        )
      }
      disabled={isDisabled}
      focusableWhenDisabled={!isDisabled}
      aria-pressed={props.selected}
      type="button"
      aria-label={
        isUnavailable || isContextDisabled ? tooltip : props.entry.displayName
      }
    >
      <HarnessMark harness={props.entry.harness} className="size-5" />
    </Toolbar.Button>
  )

  const trigger = isDisabled ? (
    <span className="relative block w-full">{button}</span>
  ) : (
    button
  )

  return (
    <div
      className="relative w-full"
      data-model-picker-provider={props.entry.instanceId}
    >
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
  selectedInstanceId: PickerTab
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
  const [hoveredInstanceId, setHoveredInstanceId] =
    useState<ProviderInstanceId | null>(null)
  const sidebarContentRef = useRef<HTMLDivElement>(null)
  const [selectedIndicatorTop, setSelectedIndicatorTop] = useState<
    number | null
  >(null)
  // Reads the selected item's place to put the indicator beside it.
  // biome-ignore lint/correctness/useExhaustiveDependencies: a harness that comes, goes or moves shifts the selected item
  useLayoutEffect(() => {
    const content = sidebarContentRef.current
    if (!content) {
      return
    }
    const selectedItem = Array.from(
      content.querySelectorAll<HTMLElement>('[data-model-picker-provider]'),
    ).find(
      (item) => item.dataset.modelPickerProvider === props.selectedInstanceId,
    )
    if (!selectedItem) {
      setSelectedIndicatorTop(null)
      return
    }
    setSelectedIndicatorTop(
      selectedItem.offsetTop + selectedItem.offsetHeight / 2 - 10,
    )
  }, [
    // Adding, removing or reordering providers moves the selected item, so the indicator re-measures.
    props.instanceEntries,
    props.selectedInstanceId,
    showFavorites,
  ])

  return (
    <Toolbar.Root
      className="flex w-11 shrink-0 flex-col overflow-hidden bg-muted/30"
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
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain max-sm:overscroll-auto [-ms-overflow-style:none] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
        <div
          ref={sidebarContentRef}
          className="relative flex min-h-full flex-col gap-1 p-1"
        >
          {selectedIndicatorTop !== null ? (
            <div
              data-model-picker-selected-indicator="true"
              className="pointer-events-none absolute right-1 z-10 h-5 w-0.75 rounded-full bg-primary top-(--indicator-y) transition-all duration-200 ease-out motion-reduce:transition-none"
              style={
                {
                  '--indicator-y': `${selectedIndicatorTop}px`,
                } as CSSProperties
              }
            />
          ) : null}
          {showFavorites ? (
            <>
              <div
                className="relative w-full"
                data-model-picker-provider={FAVORITES_TAB}
              >
                <Tooltip>
                  <TooltipTrigger
                    render={
                      <Toolbar.Button
                        className={RAIL_BUTTON_CLASS_NAME}
                        onClick={() => props.onSelectInstance(FAVORITES_TAB)}
                        type="button"
                        aria-label={'Favorites'}
                        aria-pressed={
                          props.selectedInstanceId === FAVORITES_TAB
                        }
                      >
                        <StarIcon
                          className="size-5 fill-current shrink-0"
                          aria-hidden
                        />
                      </Toolbar.Button>
                    }
                  />
                  <TooltipContent
                    side={PICKER_TOOLTIP_SIDE}
                    sideOffset={PICKER_TOOLTIP_SIDE_OFFSET}
                    align="center"
                  >
                    Favorites
                  </TooltipContent>
                </Tooltip>
              </div>
              <div className="border-b border-border/70" aria-hidden="true" />
            </>
          ) : null}

          {props.instanceEntries.map((entry) => (
            <ModelPickerSidebarItem
              key={entry.instanceId}
              entry={entry}
              instanceEntries={props.instanceEntries}
              selected={props.selectedInstanceId === entry.instanceId}
              hovered={hoveredInstanceId === entry.instanceId}
              disabledInstanceIds={props.disabledInstanceIds}
              selectableUnavailableInstanceIds={
                props.selectableUnavailableInstanceIds
              }
              getDisabledInstanceTooltip={props.getDisabledInstanceTooltip}
              onSelectInstance={props.onSelectInstance}
              setHoveredInstanceId={setHoveredInstanceId}
            />
          ))}
        </div>
      </div>
      {props.onAddProvider ? (
        <div className="shrink-0 p-1 pt-0">
          <Tooltip>
            <TooltipTrigger
              render={
                <Toolbar.Button
                  className={cn(
                    RAIL_BUTTON_CLASS_NAME,
                    'text-muted-foreground hover:text-foreground focus-visible:text-foreground',
                  )}
                  onClick={props.onAddProvider}
                  type="button"
                  aria-label={'Add provider'}
                >
                  <PlusIcon className="size-5 shrink-0" aria-hidden />
                </Toolbar.Button>
              }
            />
            <TooltipContent
              side={PICKER_TOOLTIP_SIDE}
              sideOffset={PICKER_TOOLTIP_SIDE_OFFSET}
              align="center"
            >
              Add provider
            </TooltipContent>
          </Tooltip>
        </div>
      ) : null}
    </Toolbar.Root>
  )
})
