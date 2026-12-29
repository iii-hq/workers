import { type DragEvent, useCallback, useEffect, useRef, useState } from 'react'
import {
  canDropPaneTab,
  type PaneTabSource,
  type PaneTabTarget,
  paneBodyTarget,
} from '@/lib/pane-tab-drop'
import { paneTabsOf } from '@/lib/pane-tabs'
import type { WorkspaceTab } from '@/lib/workspace-tabs'

type PanelTarget = PaneTabTarget | { paneId: string; kind: 'reorder' }

interface PanelDragState {
  fromGrip: boolean
  paneId: string
  source?: PaneTabSource
  target: PanelTarget | null
}

function tabTarget(
  paneId: string,
  event: DragEvent<HTMLElement>,
): PaneTabTarget {
  const strip = (event.target as Element).closest('[data-pane-tab-strip]')
  if (strip) {
    const tabs = strip.querySelectorAll('[role="tab"]')
    let gap = 0
    for (const tab of tabs) {
      const rect = tab.getBoundingClientRect()
      if (event.clientX < rect.left + rect.width / 2) break
      gap++
    }
    return { paneId, kind: 'into', gap }
  }
  const rect = event.currentTarget.getBoundingClientRect()
  const tabs = event.currentTarget.querySelector('[data-pane-tab-strip]')
  const top = tabs?.getBoundingClientRect().bottom ?? rect.top
  return paneBodyTarget(
    paneId,
    event.clientX - rect.left,
    rect.width,
    event.clientY - top,
    rect.bottom - top,
  )
}

function sameTarget(a: PanelTarget | null, b: PanelTarget | null) {
  return (
    a?.paneId === b?.paneId &&
    a?.kind === b?.kind &&
    (a?.kind !== 'into' || b?.kind !== 'into' || a.gap === b.gap)
  )
}

/** One native drag for a pane grip or one tab. Only the drop changes layout. */
export function usePanelDrag(tab: WorkspaceTab) {
  const [panelDrag, setPanelDrag] = useState<PanelDragState | null>(null)
  const panelDragRef = useRef<PanelDragState | null>(null)
  const clearPanelDrag = useCallback(() => {
    panelDragRef.current = null
    setPanelDrag(null)
  }, [])

  const dragging = panelDrag !== null
  useEffect(() => {
    if (!dragging) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') clearPanelDrag()
    }
    window.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('dragend', clearPanelDrag)
    window.addEventListener('drop', clearPanelDrag)
    return () => {
      window.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('dragend', clearPanelDrag)
      window.removeEventListener('drop', clearPanelDrag)
    }
  }, [dragging, clearPanelDrag])

  const startPanelDrag = (
    paneId: string,
    event: DragEvent<HTMLElement>,
    tabId?: string,
  ) => {
    // A single tab has no strip. Its grip doubles as its tab handle.
    const fromGrip = tabId === undefined
    const tabs = fromGrip ? paneTabsOf(tab, paneId) : []
    const id = tabId ?? (tabs.length === 1 ? tabs[0].id : undefined)
    const source = id ? { paneId, tabId: id } : undefined
    const next = { paneId, fromGrip, source, target: null }
    panelDragRef.current = next
    setPanelDrag(next)
    event.dataTransfer.effectAllowed = 'move'
    // An unrelated text field must never receive a tab's id.
    event.dataTransfer.setData('application/x-iii-panel', id ?? paneId)
    const image = fromGrip
      ? event.currentTarget.closest<HTMLElement>('[data-workspace-pane-id]')
      : event.currentTarget
    if (!image) return
    const rect = image.getBoundingClientRect()
    event.dataTransfer.setDragImage(
      image,
      Math.max(0, Math.min(rect.width, event.clientX - rect.left)),
      Math.max(0, Math.min(rect.height, event.clientY - rect.top)),
    )
  }

  function targetPanelDrag(target: PanelTarget | null) {
    const current = panelDragRef.current
    if (!current || sameTarget(current.target, target)) return
    const next = { ...current, target }
    panelDragRef.current = next
    setPanelDrag(next)
  }

  const panelDropEvents = (
    paneId: string,
    reorder: (from: string, to: string) => void,
    move: (source: PaneTabSource, target: PaneTabTarget) => void,
  ) => {
    function resolve(
      event: DragEvent<HTMLElement>,
      drag: PanelDragState,
    ): PanelTarget | null {
      event.stopPropagation()
      if (drag.fromGrip && drag.paneId === paneId) return null
      if (!drag.source) return { paneId, kind: 'reorder' }
      const target = tabTarget(paneId, event)
      if (canDropPaneTab(tab, drag.source, target)) return target
      // A grip can still reorder whole panes over a chat or duplicate.
      if (drag.fromGrip && target.kind === 'into' && target.gap === undefined)
        return { paneId, kind: 'reorder' }
      return null
    }
    return {
      onDragOverCapture(event: DragEvent<HTMLElement>) {
        const drag = panelDragRef.current
        if (!drag) return
        const target = resolve(event, drag)
        targetPanelDrag(target)
        event.dataTransfer.dropEffect = target ? 'move' : 'none'
        if (target) event.preventDefault()
      },
      onDragLeaveCapture(event: DragEvent<HTMLElement>) {
        if (panelDragRef.current?.target?.paneId !== paneId) return
        if (
          event.relatedTarget instanceof Node &&
          event.currentTarget.contains(event.relatedTarget)
        )
          return
        targetPanelDrag(null)
      },
      onDropCapture(event: DragEvent<HTMLElement>) {
        const drag = panelDragRef.current
        if (!drag) return
        event.preventDefault()
        const target = resolve(event, drag)
        clearPanelDrag()
        if (!target) return
        if (target.kind === 'reorder') reorder(drag.paneId, paneId)
        else if (drag.source) move(drag.source, target)
      },
    }
  }

  return {
    panelDrag,
    panelDragRef,
    clearPanelDrag,
    startPanelDrag,
    panelDropEvents,
  }
}
