import uiClasses from '@iii-dev/console-ui/ui-classes'
import {
  ChevronsDownUp,
  ChevronsUpDown,
  SlidersHorizontal,
} from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { Checkbox } from '@/components/ui/Checkbox'
import { IconButton } from '@/components/ui/IconButton'
import { LiveRegion } from '@/components/ui/LiveRegion'
import { useLiveAnnouncer } from '@/hooks/use-live-announcer'
import {
  allGroupsFolded,
  foldAllGroups,
  moveSection,
  resetSectionOrder,
  setSectionHidden,
  useContextSections,
  useFoldedGroups,
  useHiddenSections,
} from '@/lib/context-groups'
import { cn } from '@/lib/utils'
import { ReorderHandle, type ReorderTarget } from './ReorderHandle'

/**
 * Which Context sections show, and in what order: every section the panel
 * can show, the panel's own and the workers', ticked when shown, with a
 * handle to move it, and folding them all at once. A popover on a desktop, a
 * sheet on a phone.
 */
export function ContextSectionsMenu({ phone }: { phone: boolean }) {
  const [open, setOpen] = useState(false)
  const sections = useContextSections()
  const hidden = useHiddenSections()
  const ids = sections.map((section) => section.id)
  const allFolded = allGroupsFolded(useFoldedGroups(), ids)
  const { announcement, announce } = useLiveAnnouncer()
  const name = (id: string) =>
    sections.find((section) => section.id === id)?.label ?? id
  const onMove = (id: string, target: ReorderTarget) => {
    moveSection(ids, id, target)
    announce(
      'before' in target
        ? `${name(id)}, now above ${name(target.before)}`
        : `${name(id)}, now below ${name(target.after)}`,
    )
  }

  const list = (
    <ul
      data-reorder-list=""
      aria-label="Sections, in panel order"
      className="flex flex-col"
    >
      {sections.map((section) => {
        const handle = (
          <ReorderHandle
            label={section.label}
            onMove={(target) => onMove(section.id, target)}
            className={phone ? 'size-11' : 'size-8'}
          />
        )
        return (
          <li
            key={section.id}
            data-reorder-item={section.id}
            className={cn(
              'flex items-center gap-1 rounded-lg pl-2 data-[dragging]:relative data-[dragging]:z-10 data-[dragging]:bg-surface-selected data-[dragging]:shadow-floating',
              phone ? 'h-12' : 'h-control-lg',
            )}
          >
            <Checkbox
              checked={!hidden.has(section.id)}
              onChange={(event) =>
                setSectionHidden(section.id, !event.target.checked)
              }
              className="min-w-0 flex-1 self-stretch"
              label={
                <span
                  className={cn(
                    'flex min-w-0 items-center gap-2',
                    phone ? 'text-base' : 'text-sm',
                    hidden.has(section.id) && 'text-ink-faint',
                  )}
                >
                  <span className="min-w-0 flex-1 truncate">
                    {section.label}
                  </span>
                  {section.source ? (
                    <span className="shrink-0 font-mono text-xs text-ink-faint">
                      {section.source}
                    </span>
                  ) : null}
                </span>
              }
            />
            {handle}
          </li>
        )
      })}
    </ul>
  )
  const actions = (
    <div className={cn('flex flex-wrap gap-2', phone ? 'px-2 pb-2' : 'px-1.5')}>
      <Button
        variant="secondary"
        size={phone ? 'touch' : 'default'}
        onClick={() => foldAllGroups(!allFolded, ids)}
      >
        {allFolded ? (
          <ChevronsUpDown aria-hidden className="text-ink-faint" />
        ) : (
          <ChevronsDownUp aria-hidden className="text-ink-faint" />
        )}
        {allFolded ? 'Expand all' : 'Collapse all'}
      </Button>
      <Button
        variant="secondary"
        size={phone ? 'touch' : 'default'}
        onClick={resetSectionOrder}
      >
        Reset to default order
      </Button>
    </div>
  )

  if (phone) {
    return (
      <>
        <IconButton
          label="Sections"
          size="touch"
          className="shrink-0"
          onClick={() => setOpen(true)}
        >
          <SlidersHorizontal aria-hidden className="size-5" />
        </IconButton>
        <BottomSheet open={open} onOpenChange={setOpen}>
          <BottomSheetContent
            heading="Sections"
            description="Hold a handle to move a section."
            className="mx-auto max-w-115 font-inter"
          >
            <div className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain px-2 pb-1">
              {actions}
              {list}
            </div>
            <LiveRegion announcement={announcement} />
          </BottomSheetContent>
        </BottomSheet>
      </>
    )
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        render={
          <IconButton label="Sections" size="sm" className="shrink-0">
            <SlidersHorizontal aria-hidden />
          </IconButton>
        }
      />
      <PopoverContent
        align="end"
        sideOffset={4}
        collisionPadding={8}
        aria-label="Sections"
        className={cn(
          uiClasses.panel,
          'max-h-(--available-height) w-86 max-w-[calc(100vw-1rem)] overflow-y-auto',
        )}
      >
        <div className="flex flex-col px-1.5 pt-0.5">
          <span className="font-semibold">Sections</span>
          <span className="text-body text-ink-faint">
            Drag a handle to move a section.
          </span>
        </div>
        {actions}
        {list}
        <LiveRegion announcement={announcement} />
      </PopoverContent>
    </Popover>
  )
}
