/**
 * From T3 Code (apps/web/src/components/settings/SidebarRowLayoutRow.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the layout comes from this browser's storage, positions
 * are counted without the items iii does not offer, and the parts are in files
 * of their own. Two faults T3 Code has are mended: a drop after scrolling with
 * the item in hand landed beside the mark, and a drop was announced as put
 * back. Adding a spacer is announced too, and removing the second one.
 */
import {
  DndContext,
  type DragEndEvent,
  type DragMoveEvent,
  DragOverlay,
  type DragStartEvent,
  useSensor,
  useSensors,
} from '@dnd-kit/core'
import { Plus } from '@iii-workers/icons'
import {
  type KeyboardEvent as ReactKeyboardEvent,
  type RefObject,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { createPortal } from 'react-dom'
import { Button } from '@/components/shadcn/button'
import { SidebarPointerSensor } from '@/lib/sidebar-pointer-sensor'
import {
  findSidebarRowToken,
  insertSidebarRowSpacer,
  offeredSidebarRowLayout,
  SIDEBAR_ROW_LINES,
  type SidebarRowLayout,
  type SidebarRowLine,
  setSidebarRowLineKept,
  setSidebarRowTokenForm,
} from '@/lib/sidebar-row-layout'
import {
  savedSidebarRowLayout,
  saveSidebarRowLayout,
  useSidebarRowLayout,
} from '@/lib/sidebar-row-layout-store'
import {
  type Drag,
  type DragGeometry,
  type DropTarget,
  dropTargetAt,
  measureGeometry,
} from './drop-target'
import {
  moveOfferedSidebarRowToken,
  settledSidebarRowLayout,
} from './offered-items'
import { RowHeightChoice } from './RowHeightChoice'
import { ItemChip, itemLabel, Lane } from './RowLayoutLane'
import { RowLayoutPreview } from './RowLayoutPreview'

const LINE_LABELS: Record<SidebarRowLine, string> = {
  top: 'Top',
  middle: 'Middle',
  bottom: 'Bottom',
  hidden: 'Hidden',
}

const ARROWS = ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown']

/** Saves the layout and answers how the editor shows it from then on. */
function saveLayout(next: SidebarRowLayout): SidebarRowLayout {
  const settled = settledSidebarRowLayout(next)
  saveSidebarRowLayout(settled)
  return offeredSidebarRowLayout(savedSidebarRowLayout(settled))
}

/** Where an arrow key takes the item, or null when it has nowhere to go. */
function keyTarget(
  key: string,
  found: NonNullable<ReturnType<typeof findSidebarRowToken>>,
  layout: SidebarRowLayout,
): DropTarget | null {
  const { line, index, token } = found
  if (key === 'ArrowLeft') return index > 0 ? { line, index: index - 1 } : null
  if (key === 'ArrowRight')
    return index < layout[line].length - 1 ? { line, index: index + 1 } : null
  const next =
    SIDEBAR_ROW_LINES[
      SIDEBAR_ROW_LINES.indexOf(line) + (key === 'ArrowUp' ? -1 : 1)
    ]
  if (!next || (next === 'hidden' && token.id === 'title')) return null
  return { line: next, index: Math.min(index, layout[next].length) }
}

export function SidebarRowLayoutEditor({
  sensorRef,
}: {
  /** The drag in progress, for the dialog to cancel when it closes. */
  sensorRef: RefObject<SidebarPointerSensor | null>
}) {
  const stored = useSidebarRowLayout()
  const layout = offeredSidebarRowLayout(stored)
  // Nothing moves while dragging: an insertion mark shows the drop spot, and the layout changes once
  // on drop. Positions are measured when the drag starts so the mark cannot shift its own target.
  const [drag, setDrag] = useState<Drag | null>(null)
  const dragRef = useRef<Drag | null>(null)
  const geometryRef = useRef<DragGeometry | null>(null)
  const releaseRef = useRef<{ x: number; y: number } | null>(null)
  // dnd-kit asks for the announcement after the drop is handled and `dragRef` is empty again.
  const outcomeRef = useRef<'Dropped' | 'Removed' | null>(null)
  const rootRef = useRef<HTMLDivElement>(null)
  const focusKeyRef = useRef<string | null>(null)
  // Counted, so that the same words twice are two announcements.
  const [announcement, setAnnouncement] = useState({ text: '', count: 0 })
  const announce = (text: string) =>
    setAnnouncement(({ count }) => ({ text, count: count + 1 }))
  const nameOf = (key: string | number) =>
    itemLabel(findSidebarRowToken(layout, String(key))?.token.id ?? 'spacer')
  const targetAt = (key: string, point: { x: number; y: number }) => {
    const geometry = geometryRef.current
    return geometry
      ? dropTargetAt(
          geometry,
          key,
          findSidebarRowToken(layout, key)?.token.id,
          point,
        )
      : null
  }
  // Dragging is pointer only: the dialog keeps arrow keys from reaching a keyboard drag, so arrows
  // move a focused item directly instead.
  const sensors = useSensors(
    useSensor(SidebarPointerSensor, {
      distance: 4,
      touchNone: true,
      onAttach: (sensor) => {
        sensorRef.current = sensor
      },
      onFinish: () => {
        sensorRef.current = null
      },
      // dnd-kit reports moves from an effect after rendering, so a quick release can end the drag
      // before the last move arrives. The drop aims at the release point itself.
      onDrop: (point) => {
        releaseRef.current = point
        return false
      },
    }),
  )
  // Escape ends the drag before the dialog or a menu can take it, and closing the editor ends it too.
  useLayoutEffect(() => {
    const cancelOnEscape = (event: KeyboardEvent) => {
      const sensor = sensorRef.current
      if (event.key !== 'Escape' || dragRef.current === null || sensor === null)
        return
      event.preventDefault()
      event.stopPropagation()
      sensor.cancel()
    }
    window.addEventListener('keydown', cancelOnEscape, true)
    return () => {
      window.removeEventListener('keydown', cancelOnEscape, true)
      sensorRef.current?.cancel()
    }
  }, [sensorRef])
  const updateDrag = (next: Drag | null) => {
    // Drop and Escape can arrive before React renders the latest drag state.
    dragRef.current = next
    setDrag(next)
  }

  const handleDragStart = ({ active, activatorEvent }: DragStartEvent) => {
    geometryRef.current = rootRef.current
      ? measureGeometry(rootRef.current, activatorEvent)
      : null
    updateDrag({ key: String(active.id), target: null })
  }
  const handleDragMove = ({ active, delta }: DragMoveEvent) => {
    const geometry = geometryRef.current
    if (!geometry) return
    const key = String(active.id)
    const target = targetAt(key, {
      x: geometry.origin.x + delta.x,
      y: geometry.origin.y + delta.y,
    })
    const current = dragRef.current
    if (
      current?.key === key &&
      current.target?.line === target?.line &&
      current.target?.index === target?.index
    )
      return
    updateDrag({ key, target })
  }
  const endDrag = () => {
    geometryRef.current = null
    releaseRef.current = null
    updateDrag(null)
  }
  const handleDragEnd = ({ activatorEvent }: DragEndEvent) => {
    const current = dragRef.current
    const release = releaseRef.current
    // The release point is one on screen, where the lanes may have been scrolled since.
    if (rootRef.current)
      geometryRef.current = measureGeometry(rootRef.current, activatorEvent)
    const target =
      current && release ? targetAt(current.key, release) : current?.target
    outcomeRef.current = null
    if (current && target) {
      const next = moveOfferedSidebarRowToken(
        stored,
        current.key,
        target.line,
        target.index,
      )
      // A spacer let go over Hidden is gone.
      outcomeRef.current = findSidebarRowToken(next, current.key)
        ? 'Dropped'
        : 'Removed'
      saveLayout(next)
    }
    endDrag()
  }
  // A moved item remounts in its new line; its focus goes with it.
  useLayoutEffect(() => {
    const key = focusKeyRef.current
    if (key === null) return
    const element = rootRef.current?.querySelector<HTMLElement>(
      `[data-layout-key="${CSS.escape(key)}"]`,
    )
    if (!element) return
    focusKeyRef.current = null
    element.focus({ preventScroll: true })
  })
  const moveWithKey = (key: string, event: ReactKeyboardEvent) => {
    const found = findSidebarRowToken(layout, key)
    if (!found || !ARROWS.includes(event.key)) return
    event.preventDefault()
    const target = keyTarget(event.key, found, layout)
    if (target === null) return
    const next = moveOfferedSidebarRowToken(
      stored,
      key,
      target.line,
      target.index,
    )
    const saved = saveLayout(next)
    const item = itemLabel(found.token.id)
    if (findSidebarRowToken(next, key) === null) {
      // A spacer moved to Hidden is removed, so focus goes to what now sits in its place.
      const line = saved[found.line]
      focusKeyRef.current =
        (line[found.index] ?? line[found.index - 1])?.key ?? null
      announce(`Removed ${item}.`)
      return
    }
    // Saving renumbers spacers by position, so focus the token now at the moved one's place.
    focusKeyRef.current = saved[target.line][target.index]?.key ?? key
    announce(
      `${item} moved to ${LINE_LABELS[target.line]}, position ${target.index + 1} of ${saved[target.line].length}.`,
    )
  }
  const addSpacer = () => {
    const { bottom } = saveLayout(
      insertSidebarRowSpacer(stored, 'bottom', Number.POSITIVE_INFINITY).layout,
    )
    announce(
      `Added ${itemLabel('spacer')} to ${LINE_LABELS.bottom}, position ${bottom.length} of ${bottom.length}.`,
    )
  }
  const draggedToken = drag
    ? findSidebarRowToken(layout, drag.key)?.token
    : undefined

  return (
    <DndContext
      sensors={sensors}
      // Scrolling mid-drag would move everything away from the measured positions.
      autoScroll={false}
      accessibility={{
        screenReaderInstructions: {
          draggable:
            'Use the arrow keys to move this item: left and right within its line, up and down to another line.',
        },
        announcements: {
          onDragStart: ({ active }) => `Picked up ${nameOf(active.id)}.`,
          onDragOver: () => undefined,
          onDragMove: () => undefined,
          onDragEnd: ({ active }) =>
            outcomeRef.current
              ? `${outcomeRef.current} ${nameOf(active.id)}.`
              : `Put ${nameOf(active.id)} back.`,
          onDragCancel: ({ active }) => `Put ${nameOf(active.id)} back.`,
        },
      }}
      onDragStart={handleDragStart}
      onDragMove={handleDragMove}
      onDragEnd={handleDragEnd}
      onDragCancel={endDrag}
    >
      <div ref={rootRef} className="flex min-w-0 flex-col gap-5">
        <div aria-live="polite" className="sr-only">
          <span key={announcement.count}>{announcement.text}</span>
        </div>
        <RowLayoutPreview layout={stored} />
        <section className="flex flex-col gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs text-ink-faint">
              Layout · drag items to move them
            </span>
            <Button size="xs" variant="quiet" onClick={addSpacer}>
              <Plus aria-hidden />
              Spacer
            </Button>
          </div>
          <div className="flex flex-col gap-1.5">
            {SIDEBAR_ROW_LINES.map((line) => (
              <Lane
                key={line}
                line={line}
                label={LINE_LABELS[line]}
                tokens={layout[line]}
                draggingKey={drag?.key ?? null}
                insertAt={
                  drag?.target?.line === line ? drag.target.index : null
                }
                refusesDrag={line === 'hidden' && draggedToken?.id === 'title'}
                onKeyMove={moveWithKey}
                onFormChange={(key, form) =>
                  saveLayout(setSidebarRowTokenForm(stored, key, form))
                }
              />
            ))}
          </div>
        </section>
        <p className="-mt-3 text-xs text-ink-faint">
          A chat's status, such as Working or Done, shows in place of its time.
          With the time hidden, the status stays at the end of the top line. A
          chat with nothing else for that line, such as one without a project,
          names its harness there, or has its title there without one. Compact
          rows stay on one line, whatever the layout. Compact and archived rows,
          and chats under a project, always show the time. Grouped by project, a
          row starts with its title, leaves the project out and puts its other
          lines together on one below. The harness shows once a chat runs on
          another one than iii.
        </p>
        <RowHeightChoice
          same={layout.keepLines.length > 0}
          onSameChange={(kept) =>
            saveLayout(
              setSidebarRowLineKept(
                setSidebarRowLineKept(stored, 'middle', kept),
                'bottom',
                kept,
              ),
            )
          }
        />
      </div>
      {/* The dialog animates with a transform, which would offset a fixed overlay inside it.
          Outside it, the overlay must let the release through, or the next click closes the dialog. */}
      {createPortal(
        <DragOverlay
          className="pointer-events-none"
          dropAnimation={null}
          zIndex={100}
        >
          {draggedToken ? <ItemChip token={draggedToken} lifted /> : null}
        </DragOverlay>,
        document.body,
      )}
    </DndContext>
  )
}
