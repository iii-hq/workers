import { type CSSProperties, useRef, useState } from 'react'
import { type RowResize, resizeRows, withRowHeights } from '@/lib/pane-heights'
import type { PaneColumn } from '@/lib/pane-stacks'
import type { WorkspaceTab } from '@/lib/workspace-tabs'
import { ResizeHandle } from './pane-controls'

export function useRowResize(
  tab: WorkspaceTab,
  save: (id: string, change: RowResize) => void,
) {
  const [preview, setPreview] = useState<WorkspaceTab | null>(null)
  const pending = useRef<{ base: WorkspaceTab; change: RowResize } | null>(null)
  function cancel() {
    pending.current = null
    setPreview(null)
  }
  function adjust(
    track: PaneColumn,
    position: number,
    delta: number | 'reset',
  ) {
    const previous = pending.current
    if (previous && previous.base !== tab) return
    const change = resizeRows(track, position, delta, previous?.change)
    pending.current = { base: tab, change }
    setPreview(withRowHeights(tab, change))
  }
  function commit() {
    const next = pending.current
    cancel()
    if (next?.base === tab) save(tab.id, next.change)
  }
  return {
    tab: pending.current?.base === tab && preview ? preview : tab,
    adjust,
    commit,
    cancel,
  }
}

interface RowDividerProps {
  style: CSSProperties
  track: PaneColumn
  position: number
  resize: ReturnType<typeof useRowResize>
  disabled: boolean
  onStart: () => void
  onEnd: () => void
}

export function RowDivider({
  style,
  track,
  position,
  resize,
  disabled,
  onStart,
  onEnd,
}: RowDividerProps) {
  const ref = useRef<HTMLDivElement>(null)
  const above = track.rows[position - 1]
  const row = track.rows[position]
  return (
    <div className="workspace-height-divider" style={style} ref={ref}>
      <ResizeHandle
        axis="y"
        value={above.height * 100}
        disabled={disabled}
        onResize={(delta) => resize.adjust(track, position, delta)}
        onCommit={resize.commit}
        onReset={() => {
          resize.adjust(track, position, 'reset')
          resize.commit()
        }}
        onResizeStart={onStart}
        onResizeEnd={() => {
          resize.cancel()
          onEnd()
        }}
        containerWidth={() => {
          // The pane below already excludes all the column's dividers.
          const pane = ref.current?.nextElementSibling
          return (pane?.getBoundingClientRect().height ?? 0) / row.height
        }}
      />
    </div>
  )
}
