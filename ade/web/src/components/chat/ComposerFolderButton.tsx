import { type ReactNode, useEffect, useRef, useState } from 'react'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import type { ProjectColor } from '@/lib/backend/projects'
import { DirectoryPicker, type FolderPickerProps } from './DirectoryPicker'

/** An ask from outside the composer (the palette) to change one of the two. */
export interface FolderRequest {
  seq: number
  part: 'folder' | 'branch'
}

/** "Change branch": to the first of the controls beside the folder. */
export function focusProjectControl(within: HTMLElement | null) {
  within?.querySelector<HTMLElement>('[data-project-controls] button')?.focus()
}

/**
 * Folder and branch of a started chat whose Context pane is closed or has
 * them not: the same picker and the same controls as in the row, behind one
 * button. Once it was opened it stays mounted while it is not `shown`: a
 * worker's control that is making a worktree still moves the chat there.
 */
export function ComposerFolderButton({
  shown,
  inPane,
  picker,
  color,
  controls,
  lockReason,
  request,
}: {
  shown: boolean
  /** One click away in the Context pane: in a narrow composer the button
   *  gives way to the model's name. */
  inPane: boolean
  picker: FolderPickerProps
  color?: ProjectColor
  controls?: ReactNode
  lockReason: string | null
  request?: FolderRequest
}) {
  const [open, setOpen] = useState(false)
  // Counts the openings: each starts on a fresh list.
  const [opening, setOpening] = useState(0)
  const contentRef = useRef<HTMLDivElement>(null)
  const changeOpen = (next: boolean) => {
    if (next) setOpening((n) => n + 1)
    setOpen(next)
  }

  const handled = useRef(request)
  useEffect(() => {
    if (!request || handled.current === request) return
    handled.current = request
    if (!shown) return
    setOpening((n) => n + 1)
    setOpen(true)
    // After the palette has given the focus back.
    const frame = requestAnimationFrame(() => {
      if (request.part === 'branch') focusProjectControl(contentRef.current)
      else contentRef.current?.querySelector('input')?.focus()
    })
    return () => cancelAnimationFrame(frame)
  }, [request, shown])
  useEffect(() => {
    if (!shown) setOpen(false)
  }, [shown])

  if (!shown && opening === 0) return null
  const name = picker.value ?? 'No folder'
  return (
    <Popover open={open} onOpenChange={changeOpen}>
      <Tooltip>
        <TooltipTrigger
          render={
            <PopoverTrigger
              render={
                <Button
                  variant="quiet"
                  size="icon"
                  className={shown ? 'composer-folder' : 'hidden'}
                  data-in-pane={inPane || undefined}
                  aria-label={`folder and branch, current folder: ${name}`}
                />
              }
            />
          }
        >
          <FolderGlyph color={color} />
        </TooltipTrigger>
        <TooltipContent side="top">Folder and branch · {name}</TooltipContent>
      </Tooltip>
      {/* Kept mounted, as in the row: a worker's control that is making a
          worktree still moves the chat there after this closes. */}
      <PopoverContent
        ref={contentRef}
        keepMounted
        side="top"
        align="start"
        sideOffset={8}
        collisionPadding={12}
        aria-label="Folder and branch"
        className="max-h-(--available-height) w-[min(320px,calc(100vw-24px))]"
      >
        {controls ? (
          <div
            data-project-controls=""
            className="flex min-w-0 shrink-0 items-center gap-0.5"
          >
            {controls}
          </div>
        ) : null}
        {lockReason ? (
          <p className="px-2 py-1.5 text-xs text-ink-faint">{lockReason}</p>
        ) : opening > 0 ? (
          <div className="flex h-72 min-h-0 flex-col">
            <DirectoryPicker
              key={opening}
              {...picker}
              presentation="embedded"
              onSelect={() => setOpen(false)}
            />
          </div>
        ) : null}
      </PopoverContent>
    </Popover>
  )
}
