import { ListFilter, type LucideIcon } from '@iii-workers/icons'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { IconButton } from '@/components/ui/IconButton'
import {
  CONVERSATION_GROUPING_OPTIONS,
  isConversationGrouping,
} from '@/lib/conversation-groups'
import {
  CONVERSATION_KIND_OPTIONS,
  CONVERSATION_ROWS_OPTIONS,
  CONVERSATION_SORT_OPTIONS,
  type ConversationListView,
  DEFAULT_CONVERSATION_LIST_VIEW,
  describeConversationListView,
  isConversationRows,
  isConversationSort,
  isDefaultConversationListView,
  kindsLabel,
  toggleKind,
} from '@/lib/conversation-view'
import { formatBinding, shortcutPlatform } from '@/lib/keybindings/bindings'
import {
  bindingsFor,
  type KeybindingActionId,
} from '@/lib/keybindings/registry'
import { cn } from '@/lib/utils'

/** The keys of an action, as a menu writes them (⌘O, Ctrl+O). */
function shortcutText(id: KeybindingActionId): string {
  const platform = shortcutPlatform()
  const binding = bindingsFor(id, platform)[0]
  if (!binding) return ''
  return formatBinding(binding, platform).join(platform === 'mac' ? '' : '+')
}

/** Something to do with the list as a whole, below its view options. */
export interface ConversationListAction {
  label: string
  icon: LucideIcon
  shortcut?: KeybindingActionId
  onSelect: () => void
}

interface ConversationFilterMenuProps {
  view: ConversationListView
  onViewChange: (next: ConversationListView) => void
  /** Touch-sized menu rows when the list is the whole narrow page. */
  narrow?: boolean
  /**
   * The defaults in force: "Clear filters" goes back to them and the dot
   * marks a difference from them (Project grouping on an engine with chat
   * projects, chat-projects §1.3.1).
   */
  defaults?: ConversationListView
  /** The engine runs chats on harnesses: offer Group by Harness. */
  harnesses?: boolean
  /** New project, Import chats: the menu's last rows. */
  actions?: readonly ConversationListAction[]
}

interface SettingProps {
  view: ConversationListView
  onViewChange: (next: ConversationListView) => void
  /** Classes for each choice row (touch height when narrow). */
  className: string
  harnesses?: boolean
}

/** A parent row: the setting's name, then its current value on the trailing edge. */
function Setting({ label, value }: { label: string; value: string }) {
  return (
    <>
      <span>{label}</span>
      <span className="ml-auto truncate text-ink-faint">{value}</span>
    </>
  )
}

function KindChoices({ view, onViewChange, className }: SettingProps) {
  return CONVERSATION_KIND_OPTIONS.map((option) => (
    <DropdownMenuCheckboxItem
      key={option.value}
      checked={view.kinds.includes(option.value)}
      onCheckedChange={(checked) =>
        onViewChange(toggleKind(view, option.value, checked === true))
      }
      /* Multi-select: the menu stays open across toggles. */
      closeOnClick={false}
      className={className}
    >
      {option.label}
    </DropdownMenuCheckboxItem>
  ))
}

function GroupingChoices({
  view,
  onViewChange,
  className,
  harnesses = false,
}: SettingProps) {
  return (
    <DropdownMenuRadioGroup
      value={view.grouping}
      onValueChange={(value) => {
        if (isConversationGrouping(value))
          onViewChange({ ...view, grouping: value })
      }}
    >
      {CONVERSATION_GROUPING_OPTIONS.filter(
        (option) => harnesses || option.value !== 'harness',
      ).map((option) => (
        <DropdownMenuRadioItem
          key={option.value}
          value={option.value}
          className={className}
        >
          {option.label}
        </DropdownMenuRadioItem>
      ))}
    </DropdownMenuRadioGroup>
  )
}

function SortChoices({ view, onViewChange, className }: SettingProps) {
  return (
    <DropdownMenuRadioGroup
      value={view.sort}
      onValueChange={(value) => {
        if (isConversationSort(value)) onViewChange({ ...view, sort: value })
      }}
    >
      {CONVERSATION_SORT_OPTIONS.map((option) => (
        <DropdownMenuRadioItem
          key={option.value}
          value={option.value}
          className={className}
        >
          {option.label}
        </DropdownMenuRadioItem>
      ))}
    </DropdownMenuRadioGroup>
  )
}

function RowsChoices({ view, onViewChange, className }: SettingProps) {
  return (
    <DropdownMenuRadioGroup
      value={view.rows}
      onValueChange={(value) => {
        if (isConversationRows(value)) onViewChange({ ...view, rows: value })
      }}
    >
      {CONVERSATION_ROWS_OPTIONS.map((option) => (
        <DropdownMenuRadioItem
          key={option.value}
          value={option.value}
          className={className}
        >
          {option.label}
        </DropdownMenuRadioItem>
      ))}
    </DropdownMenuRadioGroup>
  )
}

/**
 * The sidebar's quiet filter affordance: one 16px glyph beside Search that
 * opens the list's view options (Type, multi-select; Group by, Sort by and
 * Rows, single choice), Clear filters, and what there is to do with the list
 * as a whole. The trigger wears a dot
 * while any setting differs from its default, so a hidden kind is never a
 * surprise.
 *
 * In a wide pane each setting is a row that pushes into a submenu, showing
 * its current value. On a narrow page there is no room beside the menu for
 * a submenu (Radix flips it off-screen), so the same choices are laid out
 * inline as four labelled sections in one scrolling menu.
 */
export function ConversationFilterMenu({
  view,
  onViewChange,
  narrow = false,
  defaults = DEFAULT_CONVERSATION_LIST_VIEW,
  harnesses = false,
  actions = [],
}: ConversationFilterMenuProps) {
  const filtering = !isDefaultConversationListView(view, defaults)
  const grouping = CONVERSATION_GROUPING_OPTIONS.find(
    (option) => option.value === view.grouping,
  )
  const sort = CONVERSATION_SORT_OPTIONS.find(
    (option) => option.value === view.sort,
  )
  const rows = CONVERSATION_ROWS_OPTIONS.find(
    (option) => option.value === view.rows,
  )
  /* Narrow rows are 40px, tall enough for a thumb without stretching the
 menu's rows past the viewport. */
  const rowClass = cn(narrow && 'min-h-10')
  const choices = { view, onViewChange, className: rowClass, harnesses }

  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <IconButton
            label="Chat view options"
            tooltip={describeConversationListView(view)}
            size={narrow ? 'touch' : 'sm'}
            data-filtering={filtering || undefined}
            className={cn('relative shrink-0', filtering && 'text-ink')}
          />
        }
      >
        <ListFilter aria-hidden />
        {/* A badge, not a wash: a filled button in the header reads as a
 stuck hover. The dot says "something is hidden" and the ink
 glyph says it is on; the tooltip says what. */}
        {filtering ? (
          <span
            aria-hidden
            className="absolute top-0.5 right-0.5 size-1.5 rounded-full bg-ink"
          />
        ) : null}
      </DropdownMenuTrigger>

      <DropdownMenuContent
        align="end"
        className={cn(
          'min-w-[12rem]',
          narrow && 'w-[min(20rem,calc(100vw-1rem))]',
        )}
      >
        {narrow ? (
          <>
            <DropdownMenuGroup>
              <DropdownMenuLabel>Type</DropdownMenuLabel>
              <KindChoices {...choices} />
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuLabel>Group by</DropdownMenuLabel>
              <GroupingChoices {...choices} />
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuLabel>Sort by</DropdownMenuLabel>
              <SortChoices {...choices} />
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuLabel>Rows</DropdownMenuLabel>
              <RowsChoices {...choices} />
            </DropdownMenuGroup>
          </>
        ) : (
          <>
            <DropdownMenuSub>
              <DropdownMenuSubTrigger className={rowClass}>
                <Setting label="Type" value={kindsLabel(view.kinds)} />
              </DropdownMenuSubTrigger>
              <DropdownMenuSubContent className="min-w-[9rem]">
                <KindChoices {...choices} />
              </DropdownMenuSubContent>
            </DropdownMenuSub>
            {/* What is listed, then how it is arranged: two questions, two blocks. */}
            <DropdownMenuSeparator />
            <DropdownMenuSub>
              <DropdownMenuSubTrigger className={rowClass}>
                <Setting
                  label="Group by"
                  value={grouping?.label ?? view.grouping}
                />
              </DropdownMenuSubTrigger>
              <DropdownMenuSubContent className="min-w-[9rem]">
                <GroupingChoices {...choices} />
              </DropdownMenuSubContent>
            </DropdownMenuSub>
            <DropdownMenuSub>
              <DropdownMenuSubTrigger className={rowClass}>
                <Setting label="Sort by" value={sort?.label ?? view.sort} />
              </DropdownMenuSubTrigger>
              <DropdownMenuSubContent className="min-w-[9rem]">
                <SortChoices {...choices} />
              </DropdownMenuSubContent>
            </DropdownMenuSub>
            <DropdownMenuSub>
              <DropdownMenuSubTrigger className={rowClass}>
                <Setting label="Rows" value={rows?.label ?? view.rows} />
              </DropdownMenuSubTrigger>
              <DropdownMenuSubContent className="min-w-[9rem]">
                <RowsChoices {...choices} />
              </DropdownMenuSubContent>
            </DropdownMenuSub>
          </>
        )}

        <DropdownMenuSeparator />
        <DropdownMenuItem
          disabled={!filtering}
          onClick={() => onViewChange(defaults)}
          className={rowClass}
        >
          Clear filters
        </DropdownMenuItem>
        {actions.length > 0 ? <DropdownMenuSeparator /> : null}
        {actions.map(({ label, icon: Icon, shortcut, onSelect }) => (
          <DropdownMenuItem
            key={label}
            onClick={onSelect}
            className={narrow ? 'min-h-10' : undefined}
          >
            <Icon aria-hidden />
            {label}
            {shortcut && !narrow ? (
              <DropdownMenuShortcut>
                {shortcutText(shortcut)}
              </DropdownMenuShortcut>
            ) : null}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
