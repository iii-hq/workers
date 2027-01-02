/*
 * The line map's preview card, from T3 Code's `TimelineMinimap.tsx`.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { type CSSProperties, createContext, useContext } from 'react'
import {
  markdownMinimapPreview,
  resolveFinalAssistantTextForTurn,
} from './timeline-minimap-items'
import type { FlatTimelineRow } from './transcript-window'

/**
 * The rows the preview reads its reply from. Not a prop: the rows change with
 * every word of a reply, and only an open preview has to be drawn for that.
 */
export const TimelineMinimapRowsContext = createContext<
  ReadonlyArray<FlatTimelineRow>
>([])

/** Display-only: it overlaps the message column, and the strip keeps tracking beneath it. */
export function TimelineMinimapPreview({
  rowIndex,
  userText,
  topPercent,
}: {
  rowIndex: number
  userText: string | null
  topPercent: number
}) {
  const assistantText = markdownMinimapPreview(
    resolveFinalAssistantTextForTurn(
      useContext(TimelineMinimapRowsContext),
      rowIndex,
    ),
  )
  return (
    <span
      className="absolute top-(--minimap-preview-top) left-8 w-80 max-w-[calc(100%-2.75rem)] -translate-y-1/2"
      style={{ '--minimap-preview-top': `${topPercent}%` } as CSSProperties}
      data-minimap-preview=""
    >
      <span className="block rounded-xl bg-popover p-3 text-left text-popover-foreground shadow-floating ring-1 ring-popover-edge">
        <span
          dir="auto"
          className="block max-w-full truncate font-medium text-sm leading-5"
        >
          {userText ?? 'User message'}
        </span>
        {assistantText ? (
          <span
            dir="auto"
            className="mt-1 line-clamp-3 max-h-15 text-muted-foreground text-sm leading-5"
          >
            {assistantText}
          </span>
        ) : null}
      </span>
    </span>
  )
}
