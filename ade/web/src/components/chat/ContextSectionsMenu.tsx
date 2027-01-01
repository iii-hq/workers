import uiClasses from '@iii-dev/console-ui/ui-classes'
import { SlidersHorizontal } from '@iii-workers/icons'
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
import { Pressable } from '@/components/ui/Pressable'
import { useLiveAnnouncer } from '@/hooks/use-live-announcer'
import {
  allGroupsFolded,
  foldAllGroups,
  moveSection,
  resetSections,
  setSectionHidden,
  useContextSections,
  useDefaultSections,
  useFoldedGroups,
  useHiddenSections,
} from '@/lib/context-groups'
import { cn } from '@/lib/utils'
import { ReorderHandle, type ReorderTarget } from './ReorderHandle'

/** The list is open: at the pointer after a right-click, else at its button. */
export interface ChoosingSections {
  at?: { x: number; y: number }
}

/** What the list says of an item that has nothing to show right now. */
function ItemLabel({
  label,
  source,
  empty,
}: {
  label: string
  source?: string
  empty: boolean
}) {
  return (
    <span className="flex min-w-0 items-center gap-2">
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {empty ? (
        <span className="shrink-0 text-xs text-ink-faint">empty</span>
      ) : null}
      {source ? (
        <span className="shrink-0 font-mono text-xs text-ink-faint">
          {source}
        </span>
      ) : null}
    </span>
  )
}

/**
 * What the Context panel shows, and in what order: every section it can
 * show, the panel's own and the workers', ticked when shown, with a handle to
 * move it, and the rows of Project each with a tick of its own. Its button
 * and a right-click on the panel open the same list. A popover on a desktop,
 * a sheet on a phone (where the sheet also folds every section, and dragging
 * in the panel would scroll).
 */
export function ContextSectionsMenu({
  phone,
  open,
  at,
  empty,
  onOpenChange,
}: {
  phone: boolean
  open: boolean
  at?: ChoosingSections['at']
  /** The ids that have nothing to show right now. */
  empty: ReadonlySet<string>
  onOpenChange: (open: boolean) => void
}) {
  const isDefault = useDefaultSections()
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
            className={phone ? 'size-11' : 'h-7 w-6'}
          />
        )
        return (
          <li
            key={section.id}
            data-reorder-item={section.id}
            className={cn(
              'rounded-sm data-[dragging]:relative data-[dragging]:z-10 data-[dragging]:bg-panel-raised data-[dragging]:shadow-floating data-[dragging]:ring-1 data-[dragging]:ring-ring/50',
            )}
          >
            <div
              className={cn(
                'flex items-center gap-1',
                phone ? 'h-12 pl-3' : 'h-8 pr-2',
              )}
            >
              {phone ? null : handle}
              <Checkbox
                checked={!hidden.has(section.id)}
                onChange={(event) =>
                  setSectionHidden(section.id, !event.target.checked)
                }
                className="min-w-0 flex-1"
                label={
                  <ItemLabel
                    label={section.label}
                    source={section.source}
                    empty={empty.has(section.id)}
                  />
                }
              />
              {phone ? handle : null}
            </div>
            {section.items ? (
              <ul aria-label={`Rows of ${section.label}`}>
                {section.items.map((item) => (
                  <li
                    key={item.id}
                    className={cn(
                      'flex items-center',
                      phone ? 'h-12 pr-12 pl-10' : 'h-8 pr-2 pl-13',
                    )}
                  >
                    <Checkbox
                      checked={!hidden.has(item.id)}
                      // Its section is hidden, so it can't show by itself.
                      disabled={hidden.has(section.id)}
                      onChange={(event) =>
                        setSectionHidden(item.id, !event.target.checked)
                      }
                      className="min-w-0 flex-1"
                      label={
                        <ItemLabel
                          label={item.label}
                          empty={empty.has(item.id)}
                        />
                      }
                    />
                  </li>
                ))}
              </ul>
            ) : null}
          </li>
        )
      })}
    </ul>
  )
  const reset = (
    <Pressable
      disabled={isDefault}
      onClick={resetSections}
      className={cn(
        'flex items-center rounded-sm px-2 text-left text-ink-faint hover:bg-surface-hover hover:text-ink disabled:pointer-events-none disabled:opacity-50',
        phone ? 'h-12 px-3' : 'h-8',
      )}
    >
      Reset to default
    </Pressable>
  )

  if (phone) {
    return (
      <>
        <IconButton
          label="Sections"
          size="touch"
          className="shrink-0"
          onClick={() => onOpenChange(true)}
        >
          <SlidersHorizontal aria-hidden />
        </IconButton>
        <BottomSheet open={open} onOpenChange={onOpenChange}>
          <BottomSheetContent
            heading="Sections"
            description="Hold a handle to move a section."
            className="mx-auto max-w-115 font-inter"
          >
            <div className="flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto overscroll-contain px-2 pb-1">
              <Button
                variant="muted"
                size="touch"
                onClick={() => foldAllGroups(!allFolded, ids)}
                className="self-start"
              >
                {allFolded ? 'Expand all' : 'Collapse all'}
              </Button>
              {list}
              {reset}
            </div>
            <LiveRegion announcement={announcement} />
          </BottomSheetContent>
        </BottomSheet>
      </>
    )
  }

  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverTrigger
        render={
          <IconButton label="Sections" size="sm" className="shrink-0">
            <SlidersHorizontal aria-hidden />
          </IconButton>
        }
      />
      <PopoverContent
        // Undefined is the button.
        anchor={
          at
            ? { getBoundingClientRect: () => new DOMRect(at.x, at.y, 0, 0) }
            : undefined
        }
        align={at ? 'start' : 'end'}
        sideOffset={at ? 0 : 4}
        collisionPadding={8}
        aria-label="Sections"
        // Important: the panel's own overflow is unlayered and would win.
        className={cn(
          uiClasses.panel,
          'max-h-(--available-height) w-72 max-w-[calc(100vw-1rem)] gap-0 overflow-y-auto! p-1.5',
        )}
      >
        <div className="flex items-baseline gap-2 px-2 pt-1 pb-1.5">
          <span className="font-semibold">Sections</span>
          <span className="text-xs text-ink-faint">Drag to reorder</span>
        </div>
        {list}
        <div className="-mx-1.5 my-1 h-px bg-border" />
        {reset}
        <LiveRegion announcement={announcement} />
      </PopoverContent>
    </Popover>
  )
}
