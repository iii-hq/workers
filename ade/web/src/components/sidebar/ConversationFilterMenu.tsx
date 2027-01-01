import { Download, ListFilter, RotateCcw } from '@iii-workers/icons'
import { type ReactNode, useId, useState } from 'react'
import { ProjectSegments } from '@/components/projects/ProjectSegments'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  BottomSheet,
  BottomSheetContent,
  BottomSheetTrigger,
} from '@/components/ui/BottomSheet'
import { ChatMenuContent } from '@/components/ui/ChatMenu'
import { IconButton } from '@/components/ui/IconButton'
import { SheetMenuRow } from '@/components/ui/SheetNavigation'
import {
  CONVERSATION_GROUPING_OPTIONS,
  isConversationGrouping,
} from '@/lib/conversation-groups'
import {
  CONVERSATION_KIND_OPTIONS,
  CONVERSATION_SORT_OPTIONS,
  type ConversationListView,
  DEFAULT_CONVERSATION_LIST_VIEW,
  describeConversationListView,
  isConversationSort,
  isDefaultConversationListView,
  toggleKind,
} from '@/lib/conversation-view'
import { cn } from '@/lib/utils'

interface ConversationFilterMenuProps {
  view: ConversationListView
  onViewChange: (next: ConversationListView) => void
  /** The list is the whole narrow page: a touch-sized trigger. */
  narrow?: boolean
  /** On a phone the options are a sheet, and the chips above the list choose
   *  whose chats it shows. */
  phone?: boolean
  /**
   * The defaults in force: "Clear filters" goes back to them and the dot
   * marks a difference from them (Project grouping on an engine with chat
   * projects, chat-projects §1.3.1).
   */
  defaults?: ConversationListView
  /** The engine runs chats on harnesses: offer Group by Harness. */
  harnesses?: boolean
  onImport?: () => void
}

/**
 * How the list is arranged: one quiet icon that opens what is listed (Type),
 * Group by and Sort by, all on show, then Clear filters and Import chats. The
 * trigger wears a dot while any setting differs from its default, so a hidden
 * kind is never a surprise.
 */
export function ConversationFilterMenu({
  view,
  onViewChange,
  narrow = false,
  phone = false,
  defaults = DEFAULT_CONVERSATION_LIST_VIEW,
  harnesses = false,
  onImport,
}: ConversationFilterMenuProps) {
  const [open, setOpen] = useState(false)
  const ids = useId()
  const filtering = !isDefaultConversationListView(view, defaults)
  const groupings = CONVERSATION_GROUPING_OPTIONS.filter(
    (option) => harnesses || option.value !== 'harness',
  )
  const trigger = (
    <IconButton
      label="Chat view options"
      size={narrow ? 'touch' : 'sm'}
      tooltip={narrow ? false : describeConversationListView(view)}
      data-filtering={filtering || undefined}
      className="relative shrink-0"
    >
      <ListFilter
        aria-hidden
        className={cn(narrow && 'size-5', filtering && 'text-ink')}
      />
      {/* A badge, not a wash: a filled button in the header reads as a stuck
          hover. The dot says "something is hidden" and the ink glyph says it
          is on; the tooltip says what. */}
      {filtering ? (
        <span
          aria-hidden
          className={cn(
            'absolute size-1.5 rounded-full bg-ink',
            narrow ? 'top-2.5 right-2' : 'top-0.5 right-0.5',
          )}
        />
      ) : null}
    </IconButton>
  )

  if (phone) {
    return (
      <BottomSheet open={open} onOpenChange={setOpen}>
        <BottomSheetTrigger asChild>{trigger}</BottomSheetTrigger>
        <BottomSheetContent heading="Chats" aria-describedby={undefined}>
          <div className="flex min-h-0 flex-col gap-4 overflow-y-auto px-4">
            <Choice legend="Group by">
              <ProjectSegments
                name={`${ids}-group`}
                idPrefix={`${ids}-group`}
                segments={groupings}
                value={view.grouping}
                onChange={(grouping) => onViewChange({ ...view, grouping })}
              />
            </Choice>
            <Choice legend="Sort by">
              <ProjectSegments
                name={`${ids}-sort`}
                idPrefix={`${ids}-sort`}
                segments={CONVERSATION_SORT_OPTIONS}
                value={view.sort}
                onChange={(sort) => onViewChange({ ...view, sort })}
              />
            </Choice>
            <div className="-mx-4 border-t border-edge pt-2">
              <SheetMenuRow
                icon={<RotateCcw aria-hidden className="size-4.5" />}
                label="Clear filters"
                showChevron={false}
                disabled={!filtering}
                onClick={() => onViewChange(defaults)}
              />
              {onImport ? (
                <SheetMenuRow
                  icon={<Download aria-hidden className="size-4.5" />}
                  label={
                    <span className="flex flex-col">
                      Import chats
                      <span className="text-sm font-normal text-ink-faint">
                        From Claude Code, Codex and others
                      </span>
                    </span>
                  }
                  onClick={() => {
                    setOpen(false)
                    onImport()
                  }}
                />
              ) : null}
            </div>
          </div>
        </BottomSheetContent>
      </BottomSheet>
    )
  }

  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <DropdownMenuTrigger render={trigger} />
      <ChatMenuContent align="end" className="min-w-52">
        <DropdownMenuGroup>
          <DropdownMenuLabel>Type</DropdownMenuLabel>
          {CONVERSATION_KIND_OPTIONS.map((option) => (
            <DropdownMenuCheckboxItem
              key={option.value}
              checked={view.kinds.includes(option.value)}
              onCheckedChange={(checked) =>
                onViewChange(toggleKind(view, option.value, checked === true))
              }
              /* Multi-select: the menu stays open across toggles. */
              closeOnClick={false}
            >
              {option.label}
            </DropdownMenuCheckboxItem>
          ))}
        </DropdownMenuGroup>
        {/* What is listed, then how it is arranged. */}
        <DropdownMenuSeparator className="my-1.5" />
        <DropdownMenuGroup>
          <DropdownMenuLabel>Group by</DropdownMenuLabel>
          <DropdownMenuRadioGroup
            value={view.grouping}
            onValueChange={(value) => {
              if (isConversationGrouping(value))
                onViewChange({ ...view, grouping: value })
            }}
          >
            {groupings.map((option) => (
              <DropdownMenuRadioItem key={option.value} value={option.value}>
                {option.label}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuGroup>
        <DropdownMenuSeparator className="my-1.5" />
        <DropdownMenuGroup>
          <DropdownMenuLabel>Sort by</DropdownMenuLabel>
          <DropdownMenuRadioGroup
            value={view.sort}
            onValueChange={(value) => {
              if (isConversationSort(value))
                onViewChange({ ...view, sort: value })
            }}
          >
            {CONVERSATION_SORT_OPTIONS.map((option) => (
              <DropdownMenuRadioItem key={option.value} value={option.value}>
                {option.label}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuGroup>
        <DropdownMenuSeparator className="my-1.5" />
        <DropdownMenuItem
          disabled={!filtering}
          onClick={() => onViewChange(defaults)}
        >
          <RotateCcw aria-hidden />
          Clear filters
        </DropdownMenuItem>
        {onImport ? (
          <DropdownMenuItem onClick={onImport}>
            <Download aria-hidden />
            Import chats
          </DropdownMenuItem>
        ) : null}
      </ChatMenuContent>
    </DropdownMenu>
  )
}

function Choice({ legend, children }: { legend: string; children: ReactNode }) {
  return (
    <fieldset className="flex min-w-0 flex-col gap-2">
      <legend className="mb-2 text-sm text-ink-faint">{legend}</legend>
      {children}
    </fieldset>
  )
}
