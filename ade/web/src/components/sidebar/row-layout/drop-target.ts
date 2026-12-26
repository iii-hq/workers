/**
 * From T3 Code (apps/web/src/components/settings/SidebarRowLayoutRow.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: a file of its own, and a lane that is scrolled out of sight
 * takes nothing.
 */
import type { SidebarRowItemId, SidebarRowLine } from '@/lib/sidebar-row-layout'

export type DropTarget = { line: SidebarRowLine; index: number }
export type Drag = { key: string; target: DropTarget | null }

export interface DragGeometry {
  origin: { x: number; y: number }
  lines: ReadonlyArray<{ line: SidebarRowLine; rect: DOMRect }>
  items: ReadonlyArray<{ key: string; line: SidebarRowLine; rect: DOMRect }>
  /** What the lanes scroll in; the dialog's header and footer cover the rest. */
  view?: DOMRect
}

export function measureGeometry(
  root: HTMLElement,
  activatorEvent: Event,
): DragGeometry {
  const pointer = activatorEvent as PointerEvent
  return {
    origin: { x: pointer.clientX ?? 0, y: pointer.clientY ?? 0 },
    view: root.closest('[data-layout-scroll]')?.getBoundingClientRect(),
    lines: [...root.querySelectorAll<HTMLElement>('[data-layout-line]')].map(
      (element) => ({
        line: element.dataset.layoutLine as SidebarRowLine,
        rect: element.getBoundingClientRect(),
      }),
    ),
    items: [...root.querySelectorAll<HTMLElement>('[data-layout-key]')].map(
      (element) => ({
        key: element.dataset.layoutKey ?? '',
        line: element.dataset.layoutItemLine as SidebarRowLine,
        rect: element.getBoundingClientRect(),
      }),
    ),
  }
}

/** The lane under the pointer, and how many of its other items sit before the pointer. */
export function dropTargetAt(
  geometry: DragGeometry,
  key: string,
  tokenId: SidebarRowItemId | undefined,
  point: { x: number; y: number },
): DropTarget | null {
  const { view } = geometry
  if (view && (point.y < view.top || point.y > view.bottom)) return null
  const lane = geometry.lines.find(
    ({ rect }) => point.y >= rect.top - 4 && point.y <= rect.bottom + 4,
  )
  if (!lane) return null
  if (lane.line === 'hidden' && tokenId === 'title') return null
  const index = geometry.items.filter(
    (item) =>
      item.line === lane.line &&
      item.key !== key &&
      (item.rect.bottom < point.y ||
        (item.rect.top <= point.y &&
          item.rect.left + item.rect.width / 2 < point.x)),
  ).length
  return { line: lane.line, index }
}
