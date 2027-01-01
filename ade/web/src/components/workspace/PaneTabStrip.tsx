import {
  Bot,
  FileDiff,
  FileText,
  GitBranch,
  Globe,
  Hand,
  HatGlasses,
  LoaderCircle,
  type LucideIcon,
  SquareTerminal,
  User,
  X,
} from '@iii-workers/icons'
import {
  type CSSProperties,
  Fragment,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
} from '@/components/shadcn/dropdown-menu'
import { IconButton } from '@/components/ui/IconButton'
import {
  RenameInput,
  TAB_LABEL,
  tabIndexForKey,
} from '@/components/workspace/TabStrip'
import { cn } from '@/lib/utils'
import type { LentMenuItem, LentTab } from '@/types/injectable-ui'

/** One tab as the strip draws it. */
export interface PaneTabView {
  id: string
  label: string
  icon: LucideIcon
  /** A tab its page lends (`lib/lent-tabs.ts`), and the page's own tab. */
  lent?: LentTab
  pageTabId?: string
}

interface PaneTabStripProps {
  tabs: readonly PaneTabView[]
  activeId: string
  /** `intoPage`: it was pointed at, and the page may take the focus. */
  onActivate: (id: string, intoPage?: boolean) => void
  onClose: (id: string) => void
  /** Move the tab at `from` to `to` (indexes into `tabs`). */
  onMove: (from: number, to: number) => void
  /** A double click on a tab with `preview`. */
  onKeep?: (id: string) => void
  canRename?: (id: string) => boolean
  onRename?: (id: string, title: string) => void
  /** The right-click menu of a tab. */
  menuOf?: (id: string) => readonly LentMenuItem[]
  /** At the end of the row, whatever scrolls. */
  end?: ReactNode
}

/** Touch: hold a tab this long to pick it up (movement scrolls instead). */
const TOUCH_PICKUP_MS = 500
/** Pointer travel that starts a mouse drag, or cancels a touch pickup. */
const PRESS_SLOP_PX = 6
/** How wide the strip's edge fades are when tabs scroll past them. */
const EDGE_FADE = '1.5rem'

interface Press {
  timer: number
  pointerId: number
  pointerType: string
  x: number
  index: number
  el: HTMLElement
}

interface Drag {
  from: number
  to: number
  dx: number
  startX: number
  pointerId: number
  el: HTMLElement
}

const GLYPHS: Record<NonNullable<LentTab['glyph']>, LucideIcon> = {
  globe: Globe,
  private: HatGlasses,
  file: FileText,
  diff: FileDiff,
  branch: GitBranch,
  terminal: SquareTerminal,
}

/** What a tab is: its state, else its picture, else its glyph. */
function TabIcon({ tab, active }: { tab: PaneTabView; active: boolean }) {
  const { icon: picture, glyph, state } = tab.lent ?? {}
  if (state === 'waiting')
    return <Hand aria-hidden className="size-4 shrink-0 text-warn" />
  if (state === 'loading')
    return (
      <LoaderCircle
        aria-hidden
        className="size-4 shrink-0 animate-spin text-ink-faint motion-reduce:animate-none"
      />
    )
  if (picture)
    return (
      <img
        src={picture}
        alt=""
        draggable={false}
        className="size-4 shrink-0 rounded-xs object-contain"
      />
    )
  const Icon = (glyph && GLYPHS[glyph]) ?? tab.icon
  return (
    <Icon
      aria-hidden
      className={cn(
        'size-4 shrink-0',
        active ? 'text-ink-faint' : 'text-ink-ghost',
      )}
    />
  )
}

const TONES: Record<NonNullable<LentTab['tone']>, string> = {
  added: 'text-ok',
  modified: 'text-warn',
  renamed: 'text-accent-ink',
  deleted: 'text-alert',
  missing: 'text-ink-ghost line-through',
}

interface TabMenu {
  id: string
  items: readonly LentMenuItem[]
  x: number
  y: number
}

/** The right-click menu a page gives for one of its tabs, at the pointer. */
function TabContextMenu({
  menu: { items, x, y },
  onRename,
  onClose,
}: {
  menu: TabMenu
  /** Absent for a tab that can't be renamed. */
  onRename?: () => void
  onClose: () => void
}) {
  const anchor = {
    getBoundingClientRect: () =>
      DOMRect.fromRect({ x, y, width: 0, height: 0 }),
  }
  const renamesRef = useRef(false)
  return (
    <DropdownMenu open onOpenChange={(open) => !open && onClose()}>
      <DropdownMenuContent
        anchor={anchor}
        sideOffset={2}
        // The field that "Rename" opens takes the focus itself.
        finalFocus={() => !renamesRef.current}
      >
        {onRename ? (
          <DropdownMenuItem
            onClick={() => {
              renamesRef.current = true
              onRename()
            }}
          >
            Rename
          </DropdownMenuItem>
        ) : null}
        {items.map((item) => (
          <Fragment key={item.id}>
            {item.separated ? <DropdownMenuSeparator /> : null}
            <DropdownMenuItem disabled={item.disabled} onClick={item.run}>
              {item.label}
            </DropdownMenuItem>
          </Fragment>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** Unsaved work, else who has it. It gives its place to the close while one
    points at the tab. */
function TabMark({ mark, unsaved }: Partial<LentTab>) {
  if (unsaved)
    return (
      <span
        aria-hidden
        data-tab-mark="unsaved"
        className="pointer-events-none absolute right-3.5 size-2 rounded-full bg-ink-faint group-hover/pane-tab:opacity-0 group-focus-within/pane-tab:opacity-0 pointer-coarse:static"
      />
    )
  if (!mark) return null
  const Icon = mark === 'person' ? User : Bot
  return (
    <Icon
      aria-hidden
      data-tab-mark={mark}
      className={cn(
        'pointer-events-none absolute right-2.5 size-4 group-hover/pane-tab:opacity-0 group-focus-within/pane-tab:opacity-0 pointer-coarse:static',
        mark === 'agent' ? 'text-accent-ink' : 'text-ink-ghost',
      )}
    />
  )
}

function prefersReducedMotion(): boolean {
  return (
    typeof window !== 'undefined' &&
    window.matchMedia?.('(prefers-reduced-motion: reduce)').matches === true
  )
}

/**
 * The tabs a workspace pane keeps open, the way a browser or an editor
 * shows them: the one on show joins the page below it, the others sit
 * quietly beside it.
 *
 * Click or the arrow keys switch (Home and End reach the ends); the close,
 * a middle click, or Delete closes; dragging a tab reorders it (a mouse
 * picks it up as it moves, a finger after a short hold), and so do
 * Mod+Shift+Left and Mod+Shift+Right. Tabs shrink toward a floor that keeps
 * the glyph and the close; past it the strip scrolls sideways, with fades
 * at the edges it can scroll toward, and the tab on show is kept in view.
 */
export function PaneTabStrip({
  tabs,
  activeId,
  onActivate,
  onClose,
  onMove,
  onKeep,
  canRename,
  onRename,
  menuOf,
  end,
}: PaneTabStripProps) {
  const [menu, setMenu] = useState<TabMenu>()
  const [renaming, setRenaming] = useState<string>()
  const stripRef = useRef<HTMLDivElement>(null)
  const endRenaming = (id: string) => {
    setRenaming(undefined)
    // After Enter or Escape the focus was in the field, and goes on from its
    // tab. Pressing elsewhere has moved it already.
    const field = document.activeElement
    if (!field?.matches('input') || !stripRef.current?.contains(field)) return
    field.closest<HTMLElement>('[data-row-tab]')?.focus()
    if (id === activeId) onActivate(id, true)
  }
  const [edges, setEdges] = useState({ start: false, end: false })
  const [drag, setDrag] = useState<{ from: number; to: number; dx: number }>()
  const pressRef = useRef<Press | null>(null)
  const dragRef = useRef<Drag | null>(null)
  const rectsRef = useRef<DOMRect[]>([])
  const suppressClickRef = useRef(false)
  // A keyboard switch or close moves focus to the tab that ends up on show. A
  // close may be refused, so that waits until its tab is gone.
  const focusActiveRef = useRef<{ closed?: string } | null>(null)

  const activeIdRef = useRef(activeId)
  activeIdRef.current = activeId
  /** Scroll the tab on show into view; returns it. */
  const reveal = useCallback((smooth: boolean) => {
    const strip = stripRef.current
    const el = strip?.querySelector<HTMLElement>(
      `[data-row-tab="${CSS.escape(activeIdRef.current)}"]`,
    )
    if (!strip || !el || strip.clientWidth === 0) return el ?? null
    const left = el.offsetLeft
    const right = left + el.offsetWidth
    const target =
      left < strip.scrollLeft
        ? left
        : right > strip.scrollLeft + strip.clientWidth
          ? right - strip.clientWidth
          : null
    if (target !== null) {
      strip.scrollTo({
        left: target,
        behavior: smooth && !prefersReducedMotion() ? 'smooth' : 'auto',
      })
    }
    return el
  }, [])

  const measure = useCallback(() => {
    const strip = stripRef.current
    if (!strip) return
    const max = strip.scrollWidth - strip.clientWidth
    const start = max > 1 && strip.scrollLeft > 1
    const end = max > 1 && strip.scrollLeft < max - 1
    setEdges((current) =>
      current.start === start && current.end === end ? current : { start, end },
    )
  }, [])

  useLayoutEffect(() => {
    const strip = stripRef.current
    if (!strip) return
    measure()
    // A strip laid out late (a pane a phone was not showing) or resized
    // keeps the tab on show in view.
    let width = strip.clientWidth
    const observer =
      typeof ResizeObserver === 'undefined'
        ? null
        : new ResizeObserver(() => {
            if (strip.clientWidth !== width) {
              width = strip.clientWidth
              reveal(false)
            }
            measure()
          })
    observer?.observe(strip)
    strip.addEventListener('scroll', measure, { passive: true })
    // A mouse wheel scrolls the strip sideways, as a browser's does.
    const onWheel = (event: WheelEvent) => {
      if (Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return
      if (strip.scrollWidth <= strip.clientWidth) return
      event.preventDefault()
      strip.scrollLeft += event.deltaY
    }
    strip.addEventListener('wheel', onWheel, { passive: false })
    return () => {
      observer?.disconnect()
      strip.removeEventListener('scroll', measure)
      strip.removeEventListener('wheel', onWheel)
    }
  }, [measure, reveal])

  // The tab on show stays in view, whatever brought it up.
  const order = tabs.map((tab) => tab.id).join('\n')
  // biome-ignore lint/correctness/useExhaustiveDependencies: the order is the trigger, not a value read here.
  useLayoutEffect(() => {
    const el = reveal(true)
    const wanted = focusActiveRef.current
    if (wanted && !tabs.some(({ id }) => id === wanted.closed)) {
      focusActiveRef.current = null
      // Never out of the page or a dialog: an agent changes tabs, too.
      const focus = document.activeElement
      if (focus === document.body || stripRef.current?.contains(focus))
        el?.focus()
    }
    measure()
  }, [activeId, order, measure, reveal])

  const cancelPress = useCallback(() => {
    const press = pressRef.current
    if (!press) return
    window.clearTimeout(press.timer)
    pressRef.current = null
  }, [])

  const beginDrag = useCallback(() => {
    const press = pressRef.current
    const strip = stripRef.current
    pressRef.current = null
    if (!press || !strip || dragRef.current) return
    rectsRef.current = Array.from(
      strip.querySelectorAll<HTMLElement>('[role="tab"]'),
    ).map((el) => el.getBoundingClientRect())
    dragRef.current = {
      from: press.index,
      to: press.index,
      dx: 0,
      startX: press.x,
      pointerId: press.pointerId,
      el: press.el,
    }
    setDrag({ from: press.index, to: press.index, dx: 0 })
  }, [])

  const endDrag = useCallback(
    (commit: boolean) => {
      const current = dragRef.current
      if (!current) return
      dragRef.current = null
      try {
        current.el.releasePointerCapture(current.pointerId)
      } catch {
        // Already released.
      }
      // The pointerup that drops a tab still clicks it: not an activation.
      suppressClickRef.current = true
      setDrag(undefined)
      if (commit && current.to !== current.from)
        onMove(current.from, current.to)
    },
    [onMove],
  )

  const dragging = drag !== undefined
  useEffect(() => {
    if (!dragging) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') endDrag(false)
    }
    // Non-passive so a touch drag moves the tab, not the page.
    const onTouchMove = (event: TouchEvent) => event.preventDefault()
    document.addEventListener('keydown', onKeyDown)
    document.addEventListener('touchmove', onTouchMove, { passive: false })
    return () => {
      document.removeEventListener('keydown', onKeyDown)
      document.removeEventListener('touchmove', onTouchMove)
    }
  }, [dragging, endDrag])

  useEffect(
    () => () => {
      if (pressRef.current) window.clearTimeout(pressRef.current.timer)
    },
    [],
  )

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (dragRef.current) return
    const id = (event.target as HTMLElement).closest<HTMLElement>(
      '[data-row-tab]',
    )?.dataset.rowTab
    const index = tabs.findIndex((tab) => tab.id === id)
    if (!id || index < 0) return
    if (event.key === 'Delete' || event.key === 'Backspace') {
      event.preventDefault()
      focusActiveRef.current = { closed: id }
      onClose(id)
      return
    }
    const mod = event.metaKey || event.ctrlKey
    if (
      mod &&
      event.shiftKey &&
      (event.key === 'ArrowLeft' || event.key === 'ArrowRight')
    ) {
      event.preventDefault()
      const to = index + (event.key === 'ArrowLeft' ? -1 : 1)
      if (to < 0 || to >= tabs.length) return
      focusActiveRef.current = {}
      onMove(index, to)
      return
    }
    const next = tabIndexForKey(event.key, index, tabs.length)
    if (next === null || mod) return
    event.preventDefault()
    focusActiveRef.current = {}
    onActivate(tabs[next].id)
  }

  const fade = `linear-gradient(to right, ${
    edges.start ? `transparent, black ${EDGE_FADE}` : 'black, black'
  }, ${edges.end ? `black calc(100% - ${EDGE_FADE}), transparent` : 'black, black'})`

  const strip = (
    <div
      ref={stripRef}
      role="tablist"
      aria-label="Panel tabs"
      aria-orientation="horizontal"
      data-pane-tab-strip=""
      data-overflow-start={edges.start || undefined}
      data-overflow-end={edges.end || undefined}
      onKeyDown={onKeyDown}
      style={{ '--pane-tab-fade': fade } as CSSProperties}
      className="flex h-control-lg min-w-0 shrink-0 items-stretch overflow-x-auto overflow-y-hidden overscroll-x-contain border-b border-edge bg-sidebar [scrollbar-width:none] [mask-image:var(--pane-tab-fade)] pointer-coarse:h-control-touch [&::-webkit-scrollbar]:hidden"
    >
      {tabs.map((tab, index) => {
        const active = tab.id === activeId
        const isDragged = drag?.from === index
        // The dragged tab follows the pointer; the ones between its old and
        // new place slide one tab over to make room.
        let shift = 0
        if (drag) {
          const width = rectsRef.current[drag.from]?.width ?? 0
          if (isDragged) shift = drag.dx
          else if (drag.from < index && index <= drag.to) shift = -width
          else if (drag.to <= index && index < drag.from) shift = width
        }
        return (
          <div
            key={tab.id}
            role="tab"
            data-row-tab={tab.id}
            // The page's commands are registered under its own tab.
            data-pane-tab-id={tab.pageTabId ?? tab.id}
            aria-selected={active}
            tabIndex={active ? 0 : -1}
            title={
              tab.lent?.hint ? `${tab.label}: ${tab.lent.hint}` : tab.label
            }
            onClick={(event) => {
              if (suppressClickRef.current) {
                suppressClickRef.current = false
                return
              }
              // Under a finger the focus would bring up the phone's keyboard.
              const { pointerType } = event.nativeEvent as PointerEvent
              onActivate(tab.id, pointerType !== 'touch')
            }}
            onKeyDown={(event) => {
              if (event.key !== 'Enter' && event.key !== ' ') return
              event.preventDefault()
              onActivate(tab.id)
            }}
            onDoubleClick={() => {
              if (tab.lent?.preview) onKeep?.(tab.id)
              else if (canRename?.(tab.id)) setRenaming(tab.id)
            }}
            onAuxClick={(event) => {
              if (event.button !== 1) return
              event.preventDefault()
              onClose(tab.id)
            }}
            onPointerDown={(event) => {
              if (event.button === 1) event.preventDefault()
              if (event.button !== 0 || dragRef.current) return
              // A press on the close or in the name's field never picks the tab up.
              if ((event.target as Element).closest('button, input')) return
              suppressClickRef.current = false
              cancelPress()
              try {
                event.currentTarget.setPointerCapture(event.pointerId)
              } catch {
                // Best effort: the press still works in place.
              }
              pressRef.current = {
                pointerId: event.pointerId,
                pointerType: event.pointerType,
                x: event.clientX,
                index,
                el: event.currentTarget,
                timer: window.setTimeout(
                  beginDrag,
                  event.pointerType === 'touch' ? TOUCH_PICKUP_MS : 2000,
                ),
              }
            }}
            onPointerMove={(event) => {
              const press = pressRef.current
              if (press && Math.abs(event.clientX - press.x) > PRESS_SLOP_PX) {
                // A finger scrolls the strip; a mouse starts the drag.
                if (press.pointerType === 'touch') cancelPress()
                else {
                  window.clearTimeout(press.timer)
                  beginDrag()
                }
              }
              const current = dragRef.current
              const rects = rectsRef.current
              if (!current || rects.length === 0) return
              const own = rects[current.from]
              const dx = Math.max(
                rects[0].left - own.left,
                Math.min(
                  rects[rects.length - 1].right - own.right,
                  event.clientX - current.startX,
                ),
              )
              // The drop slot follows the pointer: how many other tabs'
              // middles sit to its left.
              let to = 0
              for (let i = 0; i < rects.length; i++) {
                if (i === current.from) continue
                if (event.clientX > rects[i].left + rects[i].width / 2) to++
              }
              current.dx = dx
              current.to = to
              setDrag({ from: current.from, to, dx })
            }}
            onPointerUp={() => {
              cancelPress()
              endDrag(true)
            }}
            onPointerCancel={() => {
              cancelPress()
              endDrag(false)
            }}
            onContextMenu={(event) => {
              // A held finger is picking the tab up, not asking for a menu.
              if (
                pressRef.current?.pointerType === 'touch' ||
                dragRef.current
              ) {
                event.preventDefault()
                return
              }
              // The name's field keeps the browser's own menu, with its paste.
              if ((event.target as Element).closest('input')) return
              const items = menuOf?.(tab.id) ?? []
              if (items.length === 0 && !canRename?.(tab.id)) return
              event.preventDefault()
              cancelPress()
              setMenu({
                id: tab.id,
                items,
                x: event.clientX,
                y: event.clientY,
              })
            }}
            style={{ '--pane-tab-shift': `${shift}px` } as CSSProperties}
            className={cn(
              // Clipped: a finger's wider close would count as more row to scroll.
              'group/pane-tab relative flex w-44 min-w-28 shrink overflow-x-clip cursor-pointer select-none items-center gap-2 border-r border-edge pr-1 pl-3 font-inter text-body whitespace-nowrap translate-x-(--pane-tab-shift) focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset',
              active
                ? // The tab on show is the page's own surface, so it opens
                  // into it: no foot line under it.
                  'z-10 -mb-px bg-panel text-ink'
                : 'text-ink-faint hover:bg-surface-hover hover:text-ink',
              dragging && !isDragged && 'transition-transform',
              isDragged && 'z-20 cursor-grabbing shadow-floating',
            )}
          >
            <TabIcon tab={tab} active={active} />
            {renaming === tab.id ? (
              <RenameInput
                initial={tab.label}
                label={`Rename ${tab.label}`}
                className="min-w-0 flex-1 text-body text-ink"
                onCommit={(name) => {
                  endRenaming(tab.id)
                  const title = name.trim()
                  if (title && title !== tab.label) onRename?.(tab.id, title)
                }}
                onCancel={() => endRenaming(tab.id)}
              />
            ) : (
              <span
                className={cn(
                  TAB_LABEL,
                  tab.lent?.state === 'asleep' && 'opacity-60',
                  tab.lent?.preview && 'italic',
                )}
              >
                {/* A website's title may turn the text around it. */}
                <bdi className={tab.lent?.tone && TONES[tab.lent.tone]}>
                  {tab.label}
                </bdi>
                {tab.lent?.detail ? (
                  <bdi className="ml-1.5 text-xs text-ink-ghost">
                    {tab.lent.detail}
                  </bdi>
                ) : null}
                {tab.lent?.unsaved ? (
                  <span className="sr-only">, unsaved</span>
                ) : null}
                {tab.lent?.hint ? (
                  <span className="sr-only">{`, ${tab.lent.hint}`}</span>
                ) : null}
              </span>
            )}
            <TabMark mark={tab.lent?.mark} unsaved={tab.lent?.unsaved} />
            {/* The close shows on the tab on show, and on a pointer over
                (or focus in) any other; a finger always sees it. */}
            <span
              className={cn(
                'flex shrink-0',
                (!active || tab.lent?.mark || tab.lent?.unsaved) &&
                  'opacity-0 group-hover/pane-tab:opacity-100 group-focus-within/pane-tab:opacity-100 pointer-coarse:opacity-100',
              )}
            >
              <IconButton
                label={`Close ${tab.label}`}
                tooltip={false}
                size="xs"
                tabIndex={-1}
                onClick={(event) => {
                  event.stopPropagation()
                  onClose(tab.id)
                }}
              >
                <X aria-hidden className="size-4" />
              </IconButton>
            </span>
          </div>
        )
      })}
    </div>
  )
  const row = (
    <>
      {strip}
      {menu ? (
        <TabContextMenu
          menu={menu}
          onRename={
            canRename?.(menu.id) ? () => setRenaming(menu.id) : undefined
          }
          onClose={() => setMenu(undefined)}
        />
      ) : null}
    </>
  )
  // The same elements with and without an end: built anew, the strip would lose
  // its focus and its place.
  return (
    <div className="flex shrink-0">
      <div className="flex min-w-0 flex-1 flex-col">{row}</div>
      {end ? (
        <div className="flex shrink-0 items-center gap-1 border-b border-edge bg-sidebar px-1.5">
          {end}
        </div>
      ) : null}
    </div>
  )
}
