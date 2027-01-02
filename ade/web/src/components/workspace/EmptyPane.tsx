import { Search, X } from '@iii-workers/icons'
import {
  type KeyboardEvent,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from 'react'
import { engineUi } from '@/components/engine/engine-ui'
import { Button } from '@/components/shadcn/button'
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from '@/components/shadcn/input-group'
import { EmptyState } from '@/components/ui/EmptyState'
import { Kbd } from '@/components/ui/Kbd'
import { Pressable } from '@/components/ui/Pressable'
import { DESKTOP_POINTER_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { useWorkerPagesOff, WORKER_PAGES_OFF } from '@/lib/ui-slots'
import { EXT_SCREEN_PREFIX, type TabScreen } from '@/lib/workspace-tabs'
import { filterScreenOptions } from './empty-pane-search'
import type { ScreenOption } from './use-screen-options'
import '@/components/chat/conversation-design.css'
import { WORKSPACE_KEYS_WHILE_SEARCHING } from '@/lib/workspace-keys'

/** The workspace's own chords a field hands back (`lib/workspace-keys`). */
export { WORKSPACE_KEYS_WHILE_SEARCHING }

const DESKTOP_PANE_SEARCH_QUERY = `(min-width: 640px) and ${DESKTOP_POINTER_QUERY}`

interface EmptyPaneProps {
  screenOptions: ScreenOption[]
  onAttach: (screen: TabScreen) => void
  /** Present when the column can be dropped (multi-column tabs only). */
  onRemove?: () => void
}

interface OptionGroup {
  key: string
  label: string
  /** Index of the group's first option in the flat, filtered order. */
  start: number
  options: ScreenOption[]
}

/**
 * Browsing splits the console's own pages from the ones workers inject, so
 * a long tail of worker pages never buries chat and traces. A query drops
 * the grouping: results are one ranked run, best match first.
 */
function groupOptions(options: ScreenOption[], query: string): OptionGroup[] {
  if (query.trim()) {
    return options.length
      ? [{ key: 'results', label: 'Results', start: 0, options }]
      : []
  }
  const consolePages = options.filter(
    (option) => !option.value.startsWith(EXT_SCREEN_PREFIX),
  )
  const workerPages = options.filter((option) =>
    option.value.startsWith(EXT_SCREEN_PREFIX),
  )
  return [
    { key: 'console', label: 'Console', start: 0, options: consolePages },
    {
      key: 'workers',
      label: 'From workers',
      start: consolePages.length,
      options: workerPages,
    },
  ].filter((group) => group.options.length > 0)
}

/** Worker pages arrive lower-case (`browser`, `state`); a launcher row
 *  reads as a title, so the first letter is raised. Names that already
 *  carry capitals (`IDE`, `Agents & Skills`) stay as they are. */
function displayLabel(label: string): string {
  return label === label.toLowerCase()
    ? label.charAt(0).toUpperCase() + label.slice(1)
    : label
}

/**
 * The option one visual row above or below `from` in a wrapping grid: the
 * nearest row in that direction, then the column closest to the current
 * one. Measured from layout, so it follows the container-query column count
 * and steps across group boundaries without knowing either.
 */
function verticalNeighbor(
  elements: Array<HTMLElement | null>,
  from: number,
  direction: 1 | -1,
): number {
  const origin = elements[from]?.getBoundingClientRect()
  if (!origin) return from
  const originCenter = origin.left + origin.width / 2
  let best = from
  let bestRow = Number.POSITIVE_INFINITY
  let bestColumn = Number.POSITIVE_INFINITY
  elements.forEach((element, index) => {
    if (!element || index === from) return
    const rect = element.getBoundingClientRect()
    const row = direction === 1 ? rect.top - origin.top : origin.top - rect.top
    if (row < 1) return
    const column = Math.abs(rect.left + rect.width / 2 - originCenter)
    if (
      row < bestRow - 1 ||
      (Math.abs(row - bestRow) <= 1 && column < bestColumn)
    ) {
      best = index
      bestRow = row
      bestColumn = column
    }
  })
  return best
}

/**
 * An empty workspace panel is a page picker: a short title, a search field,
 * then every page as a row in a grouped card — console pages first, worker
 * pages after, each with its icon on a tile and its worker named at the end. Search and the arrow keys (in
 * both grid directions) keep it quick with dozens of worker pages; when
 * they outgrow the pane, the pane itself scrolls.
 */
export function EmptyPane({
  screenOptions,
  onAttach,
  onRemove,
}: EmptyPaneProps) {
  const [query, setQuery] = useState('')
  const [activeIndex, setActiveIndex] = useState(0)
  // The first page is the Enter target from the start, but it is only drawn
  // highlighted once a query, an arrow key or the pointer gives it a reason;
  // an untouched launcher shows every row at rest.
  const [navigated, setNavigated] = useState(false)
  const listId = useId()
  const searchRef = useRef<HTMLInputElement>(null)
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([])
  const desktopPaneSearch = useMediaQuery(DESKTOP_PANE_SEARCH_QUERY)
  const pagesOff = useWorkerPagesOff()
  const filteredOptions = useMemo(
    () => filterScreenOptions(screenOptions, query),
    [screenOptions, query],
  )
  const groups = useMemo(
    () => groupOptions(filteredOptions, query),
    [filteredOptions, query],
  )
  const activeOption = filteredOptions[activeIndex] ?? null
  const showActive = navigated || query.trim() !== ''

  useEffect(() => {
    if (desktopPaneSearch) searchRef.current?.focus()
  }, [desktopPaneSearch])

  useEffect(() => {
    if (activeIndex >= filteredOptions.length) {
      setActiveIndex(Math.max(0, filteredOptions.length - 1))
    }
  }, [activeIndex, filteredOptions.length])

  useEffect(() => {
    optionRefs.current[activeIndex]?.scrollIntoView({ block: 'nearest' })
  }, [activeIndex])

  const updateQuery = (next: string) => {
    setQuery(next)
    setActiveIndex(0)
  }

  const moveActive = (nextIndex: number) => {
    if (filteredOptions.length === 0) return
    setActiveIndex(
      (nextIndex + filteredOptions.length) % filteredOptions.length,
    )
  }

  const onSearchKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    // A modified key is a chord for the workspace (⌃⇧← steps workspaces),
    // not a move through this list: leave it to the console's keys.
    if (event.ctrlKey || event.metaKey || event.altKey) return
    switch (event.key) {
      case 'ArrowDown':
      case 'ArrowUp':
        event.preventDefault()
        if (filteredOptions.length === 0) return
        setNavigated(true)
        // The first arrow press reveals the highlight where it already is.
        if (!showActive) return
        setActiveIndex(
          verticalNeighbor(
            optionRefs.current.slice(0, filteredOptions.length),
            activeIndex,
            event.key === 'ArrowDown' ? 1 : -1,
          ),
        )
        break
      case 'ArrowRight':
      case 'ArrowLeft':
        // The caret owns left and right while there is text to move through.
        if (query) return
        event.preventDefault()
        setNavigated(true)
        if (!showActive) return
        moveActive(activeIndex + (event.key === 'ArrowRight' ? 1 : -1))
        break
      case 'Home':
      case 'End':
        if (query) return
        event.preventDefault()
        setNavigated(true)
        moveActive(event.key === 'Home' ? 0 : filteredOptions.length - 1)
        break
      case 'Enter':
        if (!activeOption) return
        event.preventDefault()
        onAttach(activeOption.value)
        break
      case 'Escape':
        // A query clears first. On an empty launcher Escape leaves it: the
        // empty panel closes when the tab can drop it, else the search lets
        // go of the caret so the workspace keys answer again.
        event.preventDefault()
        if (query) updateQuery('')
        else if (onRemove) onRemove()
        else searchRef.current?.blur()
        break
    }
  }

  return (
    <div className="conversation-surface @container relative flex min-h-0 flex-1 overflow-hidden">
      {/* Named and drawn like every other pane's ✕ (PageChrome): "close
 panel", with no tooltip. */}
      {onRemove ? (
        <Button
          variant="quiet"
          size="icon-sm"
          onClick={onRemove}
          aria-label="close panel"
          className="absolute right-2 top-2 z-10"
        >
          <span
            aria-hidden
            className="pointer-events-none absolute left-1/2 top-1/2 size-[max(100%,3rem)] -translate-1/2 pointer-fine:hidden"
          />
          <X aria-hidden className="size-4 shrink-0" />
        </Button>
      ) : null}

      <div className="flex min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 @2xl:px-6">
        {/* Anchored to the top, not centred: a centred column would slide
 the search box down under the caret as a query shrinks the list. */}
        <div className="mx-auto flex h-fit w-full max-w-2xl flex-col gap-6 pt-10 pb-12 @2xl:pt-20">
          <header className="flex flex-col gap-1">
            <h2 className="text-lg font-semibold text-foreground">New tab</h2>
            <p className="text-pretty text-sm text-muted-foreground">
              Pick a page to open in this panel.
            </p>
          </header>

          <InputGroup className="h-control-lg">
            <InputGroupAddon>
              <Search aria-hidden />
            </InputGroupAddon>
            <InputGroupInput
              ref={searchRef}
              type="search"
              name="page-search"
              value={query}
              onChange={(event) => updateQuery(event.currentTarget.value)}
              onKeyDown={onSearchKeyDown}
              // This box opens focused (a new workspace lands here), so
              // without these the workspace keys spell themselves into the
              // query, or do nothing: ⌃T, ⌃W and ⌃⇧←/→ right after ⌃T were
              // lost. None of them types a character a page search needs.
              data-keybindings-allow={WORKSPACE_KEYS_WHILE_SEARCHING}
              placeholder="Search pages"
              aria-label="search pages"
              autoComplete="off"
              role="combobox"
              aria-autocomplete="list"
              aria-controls={listId}
              aria-expanded="true"
              aria-activedescendant={
                activeOption && showActive
                  ? `${listId}-option-${activeIndex}`
                  : undefined
              }
            />
            {desktopPaneSearch && activeOption && showActive ? (
              <InputGroupAddon align="inline-end">
                <Kbd>↵</Kbd>
              </InputGroupAddon>
            ) : null}
          </InputGroup>

          <div
            id={listId}
            role="listbox"
            aria-label="available pages"
            className="flex flex-col gap-6"
          >
            {groups.map((group) => (
              // biome-ignore lint/a11y/useSemanticElements: ARIA listbox groups are not form fieldsets
              <div
                key={group.key}
                role="group"
                aria-labelledby={`${listId}-${group.key}`}
                className="flex flex-col gap-2"
              >
                <div
                  id={`${listId}-${group.key}`}
                  className="flex items-baseline gap-1.5 px-1 text-xs font-medium text-muted-foreground"
                >
                  {group.label}
                  <span aria-hidden className="tabular-nums">
                    {group.options.length}
                  </span>
                </div>
                {/* One card per group, a hairline between rows: the shadcn
                    item-group look, so a long worker list stays scannable. */}
                <div
                  role="presentation"
                  className="flex flex-col overflow-hidden rounded-xl bg-card p-1 shadow-xs ring-1 ring-card-edge"
                >
                  {group.options.map((option, offset) => {
                    const index = group.start + offset
                    const Icon = option.icon
                    const active = showActive && index === activeIndex
                    return (
                      <Pressable
                        key={option.value}
                        ref={(element) => {
                          optionRefs.current[index] = element
                        }}
                        id={`${listId}-option-${index}`}
                        role="option"
                        tabIndex={-1}
                        aria-selected={active}
                        // The screen this option attaches: the onboarding
                        // tour points at `[data-screen="traces"]`.
                        data-screen={option.value}
                        // Pointer motion, not enter: rows the arrow keys
                        // scroll under a resting cursor keep the keyboard's
                        // highlight.
                        onPointerMove={() => {
                          if (active) return
                          setNavigated(true)
                          setActiveIndex(index)
                        }}
                        onClick={() => onAttach(option.value)}
                        className="flex min-h-14 w-full min-w-0 items-center gap-3 rounded-lg px-2.5 py-2 text-left transition-[background-color] duration-(--motion-duration-fast) ease-(--motion-ease-standard) active:bg-surface-active aria-selected:bg-surface-hover"
                      >
                        <span
                          aria-hidden
                          className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted text-muted-foreground"
                        >
                          <Icon className="size-4" />
                        </span>
                        <span className="flex min-w-0 flex-1 flex-col">
                          <span className="truncate text-sm font-medium text-foreground">
                            {displayLabel(option.label)}
                          </span>
                          {option.description ? (
                            <span className="truncate text-body text-muted-foreground">
                              {option.description}
                            </span>
                          ) : null}
                        </span>
                        {option.source ? (
                          <span className="hidden shrink-0 font-mono text-xs text-muted-foreground @md:inline">
                            {option.source}
                          </span>
                        ) : null}
                      </Pressable>
                    )
                  })}
                </div>
              </div>
            ))}

            {filteredOptions.length === 0 ? (
              <div className="flex flex-col items-center gap-3 rounded-xl py-8 text-center ring-1 ring-card-edge">
                <p className="text-pretty text-sm text-muted-foreground">
                  No pages match “{query}”.
                </p>
                <Button
                  type="button"
                  variant="secondary"
                  onClick={() => {
                    updateQuery('')
                    searchRef.current?.focus()
                  }}
                >
                  Clear search
                </Button>
              </div>
            ) : null}
          </div>

          {pagesOff ? (
            <EmptyState
              compact
              {...WORKER_PAGES_OFF}
              action={{ label: 'Open Engines', onClick: engineUi.openList }}
            />
          ) : null}

          <p aria-live="polite" className="sr-only">
            {query
              ? `${filteredOptions.length} ${filteredOptions.length === 1 ? 'page' : 'pages'}`
              : ''}
          </p>
        </div>
      </div>
    </div>
  )
}
