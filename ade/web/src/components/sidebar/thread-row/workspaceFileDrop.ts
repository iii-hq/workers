/**
 * From T3 Code (apps/web/src/components/chat/workspaceFileDrop.ts and
 * `setFileDragActive` of apps/web/src/components/Sidebar.logic.ts at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: a folder is left out, as a row can only attach files, and
 * the check for images still on their way is gone with the paste that needs it.
 */
import type { DragEvent } from 'react'

interface WorkspaceFileDropHost {
  setDragActive(active: boolean): void
  addFiles(files: File[]): void
}

export function isFileDrag(event: Pick<DragEvent, 'dataTransfer'>): boolean {
  return [...event.dataTransfer.types].includes('Files')
}

function movedWithinDropTarget(event: DragEvent): boolean {
  return (
    event.relatedTarget !== null &&
    event.currentTarget.contains(event.relatedTarget as Node)
  )
}

function transferredFiles(dataTransfer: DataTransfer): File[] {
  if (!dataTransfer.items) return Array.from(dataTransfer.files)
  const files: File[] = []
  for (const item of dataTransfer.items) {
    if (item.kind !== 'file' || item.webkitGetAsEntry()?.isDirectory) continue
    const file = item.getAsFile()
    if (file) files.push(file)
  }
  return files
}

export function makeWorkspaceFileDropHandlers(host: WorkspaceFileDropHost) {
  return {
    onDragEnter(event: DragEvent) {
      if (!isFileDrag(event)) return
      event.preventDefault()
      if (movedWithinDropTarget(event)) return
      host.setDragActive(true)
    },
    onDragOver(event: DragEvent) {
      if (!isFileDrag(event)) return
      event.preventDefault()
      event.dataTransfer.dropEffect = 'copy'
      host.setDragActive(true)
    },
    onDragLeave(event: DragEvent) {
      if (!isFileDrag(event)) return
      event.preventDefault()
      if (movedWithinDropTarget(event)) return
      host.setDragActive(false)
    },
    onDrop(event: DragEvent) {
      if (!isFileDrag(event)) return
      event.preventDefault()
      host.setDragActive(false)
      const files = transferredFiles(event.dataTransfer)
      if (files.length > 0) host.addFiles(files)
    },
  }
}

/**
 * Around the rows: a file let go where no row takes it. The browser would open
 * it in the console's place.
 */
export const refuseStrayFiles = {
  onDragOver(event: DragEvent) {
    if (event.defaultPrevented || !isFileDrag(event)) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'none'
  },
  onDrop(event: DragEvent) {
    if (isFileDrag(event)) event.preventDefault()
  },
}

const fileDragClears = new Set<(active: false) => void>()
function clearFileDrags() {
  const clears = [...fileDragClears]
  fileDragClears.clear()
  for (const clear of clears) clear(false)
}

/**
 * A file drag that ends outside every drop target (Escape, or a drop elsewhere)
 * sends no dragleave to the row it last entered, so the window's dragend clears it.
 */
export function setFileDragActive(
  setActive: (active: boolean) => void,
  active: boolean,
) {
  setActive(active)
  if (!active) {
    if (fileDragClears.delete(setActive) && fileDragClears.size === 0) {
      window.removeEventListener('dragend', clearFileDrags)
    }
    return
  }
  if (fileDragClears.size === 0)
    window.addEventListener('dragend', clearFileDrags, { once: true })
  fileDragClears.add(setActive)
}
