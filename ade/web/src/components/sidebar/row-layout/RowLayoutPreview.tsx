/**
 * From T3 Code (apps/web/src/components/settings/SidebarRowLayoutRow.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: there is one machine, and a sample cannot be selected.
 */
import { RefreshCw } from '@iii-workers/icons'
import {
  type CSSProperties,
  type SyntheticEvent,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { readPageSidebarWidth } from '@/components/ui/PageSidebar'
import type { SidebarRowLayout } from '@/lib/sidebar-row-layout'
import { PreviewRow } from './PreviewRow'
import {
  previewConversations,
  seededPreviewRandom,
} from './preview-conversations'
import '../conversation-tree.css'

const PREVIEW_MIN_WIDTH = 160
/** The chat list's own, until someone drags its edge (`ChatPanel`). */
const CHAT_LIST_WIDTH = 220

const readSidebarWidth = () =>
  readPageSidebarWidth('console:chat:conversations') ?? CHAT_LIST_WIDTH

const swallow = (event: SyntheticEvent) => {
  event.preventDefault()
  event.stopPropagation()
}

/** Sample chats drawn by the sidebar's own row, so the preview cannot drift from the sidebar. */
export function RowLayoutPreview({ layout }: { layout: SidebarRowLayout }) {
  const [seed, setSeed] = useState<number | null>(null)
  // Starts at the sidebar's own width, so the preview wraps and truncates where the sidebar does.
  const [width, setWidth] = useState(readSidebarWidth)
  const [now] = useState(() => Date.now())
  const chats = previewConversations({
    now,
    random: seed === null ? null : seededPreviewRandom(seed),
  })
  return (
    <section className="flex min-w-0 flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-ink-faint">
        <span>Preview</span>
        <Button
          size="xs"
          variant="quiet"
          onClick={() => setSeed(Math.floor(Math.random() * 2 ** 32))}
        >
          <RefreshCw aria-hidden />
          Randomize
        </Button>
      </div>
      {/* The whole box scrolls, so the wheel works anywhere over the preview. */}
      <div className="flex max-h-96 justify-center overflow-y-auto overscroll-contain rounded-lg border border-border bg-muted px-4 py-3">
        <div
          className="relative h-fit w-(--row-preview-width) max-w-full shrink-0 rounded-md bg-sidebar"
          style={{ '--row-preview-width': `${width}px` } as CSSProperties}
        >
          {/* Rows hover like the sidebar's, but nothing on a sample does anything: caught here
              before any row control can act. */}
          <div
            data-row-preview=""
            className="iii-ui-tree conversation-tree"
            onClickCapture={swallow}
            onContextMenuCapture={swallow}
            onDoubleClickCapture={swallow}
            onKeyDownCapture={(event) => {
              if (event.key !== 'Tab' && event.key !== 'Escape') swallow(event)
            }}
            onMouseDownCapture={swallow}
            onPointerDownCapture={(event) => event.stopPropagation()}
          >
            {chats.map((chat) => (
              <PreviewRow
                key={chat.conversation.id}
                chat={chat}
                layout={layout}
              />
            ))}
          </div>
          <PreviewWidthHandle
            width={width}
            onWidthChange={(next) =>
              setWidth(Math.max(PREVIEW_MIN_WIDTH, Math.round(next)))
            }
            onReset={() => setWidth(readSidebarWidth())}
          />
        </div>
      </div>
    </section>
  )
}

/** The width a column in the box can have, inside its padding. */
const roomIn = (box: HTMLElement) => box.clientWidth - 32

/** Drags the preview's right edge like the sidebar's own resize handle; the column is centered,
 *  so it grows by twice the pointer's travel. Arrow keys step it, double-click resets it. */
function PreviewWidthHandle(props: {
  width: number
  onWidthChange: (width: number) => void
  onReset: () => void
}) {
  const dragRef = useRef<{ x: number; width: number } | null>(null)
  const handleRef = useRef<HTMLDivElement>(null)
  // The column cannot outgrow the preview box, so neither can the width it is given.
  const [room, setRoom] = useState(0)
  useLayoutEffect(() => {
    const box = handleRef.current?.parentElement?.parentElement
    if (!box) return
    const measure = () => setRoom(roomIn(box))
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(box)
    return () => observer.disconnect()
  }, [])
  const resize = (handle: HTMLElement, width: number) => {
    const box = handle.parentElement?.parentElement
    if (!box) return
    setRoom(roomIn(box))
    props.onWidthChange(Math.min(width, roomIn(box)))
  }
  return (
    // biome-ignore lint/a11y/useSemanticElements: a separator that can be dragged, which <hr> is not.
    <div
      ref={handleRef}
      role="separator"
      aria-orientation="vertical"
      aria-label="Preview width"
      aria-valuenow={props.width}
      aria-valuemin={PREVIEW_MIN_WIDTH}
      aria-valuemax={Math.max(room, props.width)}
      tabIndex={0}
      className="absolute inset-y-0 -right-2 w-3 cursor-col-resize touch-none rounded-sm outline-none after:absolute after:inset-y-2 after:left-1/2 after:w-0.5 after:-translate-x-1/2 after:rounded-full after:bg-border hover:after:bg-primary/60 focus-visible:after:bg-primary"
      onPointerDown={(event) => {
        event.currentTarget.setPointerCapture(event.pointerId)
        dragRef.current = { x: event.clientX, width: props.width }
      }}
      onPointerMove={(event) => {
        const drag = dragRef.current
        if (drag)
          resize(event.currentTarget, drag.width + (event.clientX - drag.x) * 2)
      }}
      onPointerUp={() => {
        dragRef.current = null
      }}
      onPointerCancel={() => {
        dragRef.current = null
      }}
      onDoubleClick={props.onReset}
      onKeyDown={(event) => {
        if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
        event.preventDefault()
        resize(
          event.currentTarget,
          props.width + (event.key === 'ArrowRight' ? 16 : -16),
        )
      }}
    />
  )
}
