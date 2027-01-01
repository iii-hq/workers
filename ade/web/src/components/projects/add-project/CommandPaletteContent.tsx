/**
 * The frame of a page in the palette: the field with its button, the list, the
 * keys at the bottom.
 *
 * Taken from T3 Code (apps/web/src/components/CommandPaletteContent.tsx,
 * CommandPaletteResults.tsx and ui/command.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: the browser leaves rows out of sight undrawn, so the list isn't
 * virtualized; on a phone the rows are for a finger and the keys are left out.
 */
import { Autocomplete } from '@base-ui/react/autocomplete'
import { ArrowLeft } from '@iii-workers/icons'
import {
  type KeyboardEvent,
  type ReactNode,
  type Ref,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
} from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { Kbd } from '@/components/ui/Kbd'
import { cn } from '@/lib/utils'
import { PickerRowContent } from './CommandPaletteAddProject'
import type {
  CommandPaletteActionItem,
  CommandPaletteGroup,
} from './palette-logic'

export type PaletteKeyEvent = KeyboardEvent<HTMLInputElement> & {
  preventBaseUIHandler: () => void
}

export interface CommandPaletteContentHandle {
  focus: () => void
  /** The caret goes to the end of what the field holds now. */
  caretToEnd: () => void
}

interface CommandPaletteContentProps {
  readonly ref?: Ref<CommandPaletteContentHandle>
  readonly label: string
  readonly phone: boolean
  readonly query: string
  readonly placeholder: string
  /** A path or an address: written from left to right. */
  readonly leftToRight: boolean
  readonly inputAccessory?: ReactNode
  readonly describedBy?: string
  readonly onQueryChange: (query: string) => void
  readonly onKeyDown: (event: PaletteKeyEvent) => void
  readonly onBack: () => void
  readonly groups: readonly CommandPaletteGroup[]
  /** Whether Enter takes the first row while none was chosen. */
  readonly autoHighlight: boolean
  readonly highlighted: string | null
  readonly onHighlight: (value: string | null) => void
  readonly pendingItemValue: string | null
  readonly onExecuteItem: (item: CommandPaletteActionItem) => void
  readonly emptyStateMessage: string
  readonly footerActionLabel?: string
  /** What stands above the list. */
  readonly children?: ReactNode
}

export function CommandPaletteContent({
  ref,
  label,
  phone,
  query,
  placeholder,
  leftToRight,
  inputAccessory,
  describedBy,
  onQueryChange,
  onKeyDown,
  onBack,
  groups,
  autoHighlight,
  highlighted,
  onHighlight,
  pendingItemValue,
  onExecuteItem,
  emptyStateMessage,
  footerActionLabel,
  children,
}: CommandPaletteContentProps) {
  const inputRef = useRef<HTMLInputElement>(null)
  useImperativeHandle(ref, () => ({
    focus: () => inputRef.current?.focus(),
    caretToEnd: () => {
      const input = inputRef.current
      if (!input) return
      input.focus()
      input.setSelectionRange(input.value.length, input.value.length)
      input.scrollLeft = input.scrollWidth
    },
  }))
  useLayoutEffect(() => inputRef.current?.focus(), [])

  const itemOf = new Map(
    groups.flatMap((group) => group.items.map((item) => [item.value, item])),
  )
  const values = groups.map((group) => ({
    value: group.value,
    label: group.label,
    items: group.items.map((item) => item.value),
  }))
  // The keys count only the rows that can be chosen.
  const choosable = values.map((group) => ({
    ...group,
    items: group.items.filter((value) => !itemOf.get(value)?.disabled),
  }))
  return (
    <Autocomplete.Root
      inline
      open
      mode="none"
      items={choosable}
      autoHighlight={autoHighlight ? 'always' : false}
      keepHighlight
      value={query}
      onValueChange={(next, details) => {
        // Choosing a row must not write its name into the field.
        if (details.reason === 'item-press') return
        onQueryChange(next)
      }}
      onItemHighlighted={(value) =>
        onHighlight(typeof value === 'string' ? value : null)
      }
    >
      <div className="flex h-12 shrink-0 items-center gap-1.5 pr-3 pl-2">
        <IconButton
          label="Back"
          tooltip={false}
          size={phone ? 'touch' : 'sm'}
          onMouseDown={(event) => event.preventDefault()}
          onClick={onBack}
        >
          <ArrowLeft aria-hidden className="size-4" />
        </IconButton>
        <Autocomplete.Input
          ref={inputRef}
          aria-label={label}
          aria-describedby={describedBy}
          placeholder={placeholder}
          dir={leftToRight ? 'ltr' : 'auto'}
          // Under 16px a phone zooms the page on focus.
          className="h-full min-w-0 flex-1 bg-transparent text-base text-foreground outline-none placeholder:text-ink-ghost"
          autoCapitalize="none"
          autoCorrect="off"
          autoComplete="off"
          spellCheck={false}
          enterKeyHint="go"
          onKeyDown={onKeyDown}
        />
        {inputAccessory}
      </div>
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain">
        {children}
        {groups.length === 0 ? (
          <p className="px-4 py-10 text-center text-sm text-muted-foreground">
            {emptyStateMessage}
          </p>
        ) : null}
        <Autocomplete.List
          aria-label={label}
          className="scroll-py-1.5 p-1.5 empty:p-0"
        >
          {values.map((group) => (
            <Autocomplete.Group
              key={group.value}
              items={
                choosable.find(({ value }) => value === group.value)?.items
              }
              className="pb-1"
            >
              {group.label ? (
                <Autocomplete.GroupLabel className="px-2.5 pt-2 pb-1 text-xs font-medium text-muted-foreground">
                  {group.label}
                </Autocomplete.GroupLabel>
              ) : null}
              {group.items.map((value) => {
                const item = itemOf.get(value)
                return item ? (
                  <CommandPaletteResultRow
                    key={value}
                    item={item}
                    phone={phone}
                    isActive={highlighted === value}
                    isPending={pendingItemValue === value}
                    onExecuteItem={onExecuteItem}
                  />
                ) : null
              })}
            </Autocomplete.Group>
          ))}
        </Autocomplete.List>
      </div>
      {phone ? null : (
        <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1.5 border-t border-border bg-muted/50 px-4 py-2.5 text-sm font-medium text-muted-foreground">
          <Hint keys={['↑', '↓']}>Navigate</Hint>
          {footerActionLabel ? (
            <Hint keys={['Enter']}>{footerActionLabel}</Hint>
          ) : null}
          <Hint keys={['Backspace']}>Back</Hint>
          <Hint keys={['Esc']}>Back</Hint>
        </div>
      )}
    </Autocomplete.Root>
  )
}

function Hint({
  keys,
  children,
}: {
  keys: readonly string[]
  children: ReactNode
}) {
  return (
    <span className="flex items-center gap-1.5">
      {keys.map((key) => (
        <Kbd key={key}>{key}</Kbd>
      ))}
      {children}
    </span>
  )
}

function CommandPaletteResultRow({
  item,
  phone,
  isActive,
  isPending,
  onExecuteItem,
}: {
  item: CommandPaletteActionItem
  phone: boolean
  isActive: boolean
  isPending: boolean
  onExecuteItem: (item: CommandPaletteActionItem) => void
}) {
  const row = cn(
    // The browser skips drawing the rows out of sight.
    'flex items-center gap-2 rounded-lg px-2.5 py-1.5 outline-none select-none [contain-intrinsic-size:auto_2rem] [content-visibility:auto]',
    phone ? 'min-h-12' : 'min-h-8',
  )
  const content = (
    <PickerRowContent
      icon={item.icon}
      phone={phone}
      // What a row that can't be chosen says is why, and an option says what it
      // does: all of it stays.
      beside={!phone && !item.disabled && item.checked === undefined}
      title={<span className="truncate">{item.title}</span>}
      description={item.description}
    />
  )
  // Enter and a click pass it by; the button in it says what it needs.
  if (item.disabled)
    return (
      <div className={row}>
        <span className="flex min-w-0 flex-1 items-center gap-2 opacity-64">
          {content}
        </span>
        {item.action}
      </div>
    )
  const option = (
    <Autocomplete.Item
      value={item.value}
      aria-busy={isPending || undefined}
      {...(item.checked === undefined ? {} : { 'aria-checked': item.checked })}
      // The field keeps the caret while the mouse picks a row.
      onMouseDown={(event) => event.preventDefault()}
      onClick={() => onExecuteItem(item)}
      className={cn(
        row,
        'cursor-pointer data-highlighted:bg-surface-hover',
        isActive && 'bg-surface-hover',
        isPending && 'opacity-64',
        item.action && 'min-w-0 flex-1',
      )}
    >
      {content}
      {item.titleTrailingContent}
    </Autocomplete.Item>
  )
  // Beside the option, not in it: nothing in an option can be reached by key.
  return item.action ? (
    <div className="flex items-center gap-1 pr-2.5">
      {option}
      {item.action}
    </div>
  ) : (
    option
  )
}
