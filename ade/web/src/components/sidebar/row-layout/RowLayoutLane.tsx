/**
 * From T3 Code (apps/web/src/components/settings/SidebarRowLayoutRow.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: its own tokens, icons and menu, and a file of its own.
 */
import { useDraggable } from '@dnd-kit/core'
import {
  Bot,
  ChevronDown,
  CircleDot,
  Clock,
  Cpu,
  Folder,
  FolderKanban,
  GitPullRequest,
  GripVertical,
  type IconComponent,
  Laptop,
  Terminal,
  Type,
} from '@iii-workers/icons'
import type { KeyboardEvent, ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ChatMenuContent, ChatMenuRadioItem } from '@/components/ui/ChatMenu'
import { Pressable } from '@/components/ui/Pressable'
import {
  SIDEBAR_ROW_ITEMS,
  type SidebarRowItemForm,
  type SidebarRowItemId,
  type SidebarRowLine,
  type SidebarRowToken,
  sidebarRowItemForms,
} from '@/lib/sidebar-row-layout'
import { cn } from '@/lib/utils'

const ITEM_ICONS: Record<Exclude<SidebarRowItemId, 'spacer'>, IconComponent> = {
  title: Type,
  projectIcon: FolderKanban,
  projectName: Folder,
  environment: Laptop,
  terminals: Terminal,
  subagents: Bot,
  pullRequest: GitPullRequest,
  issues: CircleDot,
  agents: Cpu,
  time: Clock,
}

const ITEM_LABELS = new Map<SidebarRowItemId, string>(
  SIDEBAR_ROW_ITEMS.map((item) => [item.id, item.label]),
)

export const itemLabel = (id: SidebarRowItemId) => ITEM_LABELS.get(id) ?? id

/** What each form is called, for the chip and its menu. */
const FORM_LABELS: Record<SidebarRowItemForm, string> = {
  compact: 'Icon only',
  wide: 'Icon and name',
  truncate: 'One line',
  wrap: 'Wrap to two lines',
}

export interface ChipActions {
  onKeyMove: (key: string, event: KeyboardEvent) => void
  onFormChange: (key: string, form: SidebarRowItemForm) => void
}

export function Lane(
  props: ChipActions & {
    line: SidebarRowLine
    label: string
    tokens: ReadonlyArray<SidebarRowToken>
    draggingKey: string | null
    insertAt: number | null
    refusesDrag: boolean
  },
) {
  const hidden = props.line === 'hidden'
  // The insertion index skips the dragged item, matching how a move removes it first.
  const nodes: ReactNode[] = []
  let position = 0
  const marker = (
    <span
      key="insert"
      aria-hidden
      data-insertion-mark=""
      // Negative margins cancel the lane's gap, so the mark does not push items aside.
      className="-mx-1 h-5 w-0.5 shrink-0 rounded-full bg-primary"
    />
  )
  for (const token of props.tokens) {
    if (props.insertAt === position && token.key !== props.draggingKey)
      nodes.push(marker)
    if (token.key !== props.draggingKey) position++
    nodes.push(
      <DraggableChip
        key={token.key}
        token={token}
        line={props.line}
        dragging={token.key === props.draggingKey}
        onKeyMove={props.onKeyMove}
        onFormChange={props.onFormChange}
      />,
    )
  }
  if (props.insertAt !== null && props.insertAt >= position) nodes.push(marker)
  return (
    // biome-ignore lint/a11y/useSemanticElements: a line of the row, not a form's fieldset.
    <div
      data-layout-line={props.line}
      role="group"
      aria-label={props.label}
      className={cn(
        'flex min-h-11 items-center gap-3 rounded-lg px-3 py-1.5',
        hidden ? 'border border-dashed border-border' : 'bg-muted/50',
        props.insertAt !== null &&
          'bg-surface-selected ring-1 ring-ring/50 ring-inset',
        props.refusesDrag && 'opacity-50',
      )}
    >
      <span className="w-14 shrink-0 text-xs text-ink-faint">
        {props.label}
      </span>
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
        {nodes}
        {hidden && props.tokens.length === 0 && props.insertAt === null ? (
          <span className="text-xs text-ink-faint">
            Drop an item here to hide it.
          </span>
        ) : null}
      </div>
    </div>
  )
}

function DraggableChip(
  props: ChipActions & {
    token: SidebarRowToken
    line: SidebarRowLine
    dragging: boolean
  },
) {
  const { attributes, listeners, setNodeRef } = useDraggable({
    id: props.token.key,
  })
  const name = itemLabel(props.token.id)
  const chip = (
    <Pressable
      ref={setNodeRef}
      {...attributes}
      {...listeners}
      onKeyDown={(event) => props.onKeyMove(props.token.key, event)}
      data-layout-key={props.token.key}
      data-layout-item-line={props.line}
      aria-label={`Move ${name}`}
      className={cn(
        'cursor-grab touch-none rounded-md active:cursor-grabbing',
        props.token.id === 'spacer' && 'min-w-16 flex-1',
        props.dragging && props.token.form === null && 'opacity-40',
      )}
    >
      <ItemChip token={props.token} joined={props.token.form !== null} />
    </Pressable>
  )
  if (props.token.id === 'spacer') return chip
  const tooltip = (
    <Tooltip>
      <TooltipTrigger render={chip} />
      <TooltipContent side="top">{name}</TooltipContent>
    </Tooltip>
  )
  if (props.token.form === null) return tooltip
  return (
    <span
      className={cn(
        'inline-flex h-7 items-center rounded-md border border-border bg-background pr-0.5',
        props.dragging && 'opacity-40',
      )}
    >
      {tooltip}
      <ItemFormMenu
        token={props.token}
        name={name}
        onFormChange={props.onFormChange}
      />
    </span>
  )
}

/** Icon only keeps a name, such as the machine's, off the sidebar; hover still shows it. */
function ItemFormMenu({
  token,
  name,
  onFormChange,
}: {
  token: SidebarRowToken
  name: string
  onFormChange: ChipActions['onFormChange']
}) {
  const forms = sidebarRowItemForms(token.id)
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            size="icon-xs"
            variant="quiet"
            aria-label={`Show ${name} as`}
          />
        }
      >
        <ChevronDown aria-hidden />
      </DropdownMenuTrigger>
      <ChatMenuContent align="start">
        <DropdownMenuGroup>
          <DropdownMenuLabel>Show {name} as</DropdownMenuLabel>
          <DropdownMenuRadioGroup
            value={token.form}
            onValueChange={(value) => {
              const form = forms.find((known) => known === value)
              if (form) onFormChange(token.key, form)
            }}
          >
            {forms.map((form) => (
              <ChatMenuRadioItem key={form} value={form} closeOnClick>
                {FORM_LABELS[form]}
              </ChatMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
        </DropdownMenuGroup>
      </ChatMenuContent>
    </DropdownMenu>
  )
}

/** A chip names its item; the preview above shows how the sidebar draws it. */
export function ItemChip(props: {
  token: SidebarRowToken
  lifted?: boolean
  joined?: boolean
}) {
  if (props.token.id === 'spacer') {
    return (
      <span className="flex h-7 w-full items-center justify-center rounded-md border border-dashed border-border px-2 text-xs text-ink-faint">
        space
      </span>
    )
  }
  const Icon = ITEM_ICONS[props.token.id]
  return (
    <span
      className={cn(
        'inline-flex max-w-56 items-center gap-1.5 rounded-md pl-1 text-xs text-ink',
        props.joined
          ? 'h-6 pr-0.5'
          : 'h-7 border border-border bg-background pr-2',
        props.lifted && 'shadow-floating',
      )}
    >
      <GripVertical aria-hidden className="size-4 shrink-0 text-ink-ghost" />
      <Icon aria-hidden className="size-4 shrink-0 text-ink-faint" />
      <span className="min-w-0 truncate">{itemLabel(props.token.id)}</span>
      {props.token.form ? (
        <span className="shrink-0 text-ink-faint">
          {FORM_LABELS[props.token.form]}
        </span>
      ) : null}
      {props.lifted && props.token.form ? (
        <ChevronDown aria-hidden className="size-4 shrink-0 text-ink-faint" />
      ) : null}
    </span>
  )
}
