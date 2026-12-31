/**
 * The Workers page's form controls: the shared inputs, choices, selects and
 * settings rows in the page's look (`pages/Workers/workers.css`).
 */

import type { ComponentProps } from 'react'
import { Button } from '@/components/shadcn/button'
import { Input } from '@/components/shadcn/input'
import {
  SelectContent,
  SelectItem,
  SelectTrigger,
} from '@/components/shadcn/select'
import { cn } from '@/lib/utils'
import { KeyCombo } from './KeyCombo'
import { List } from './List'
import { SegmentedControl, type SegmentedControlProps } from './ModeToggle'
import { Selector, type SelectorProps } from './Selector'
import { SettingsField, SettingsRow } from './Settings'

/** A text field; `machine` for a path, a command or a version. */
export function WorkersInput({
  machine = false,
  className,
  ...props
}: ComponentProps<typeof Input> & {
  machine?: boolean
  /** Layout only. */
  className?: string
}) {
  return (
    <Input
      {...props}
      className={cn('wk-input', machine && 'wk-machine', className)}
    />
  )
}

/** A search field's input: room for the magnifier and the clear button. */
export function WorkersSearchInput(
  props: Omit<ComponentProps<typeof Input>, 'className'>,
) {
  return (
    <Input
      {...props}
      className="wk-input pl-9 pr-9 [&::-webkit-search-cancel-button]:hidden"
    />
  )
}

/** One of a few, side by side, as wide as its words. */
export function WorkersChoice<T extends string>(
  props: Omit<SegmentedControlProps<T>, 'className' | 'variant'>,
) {
  return <SegmentedControl {...props} variant="radio" className="wk-seg" />
}

const PICKER = {
  version: {
    className: 'wk-version',
    contentClassName: 'wk-popover max-h-[min(22rem,var(--available-height))]',
  },
  dependency: { contentClassName: 'wk-popover wk-dependency-picker' },
  reference: { contentClassName: 'wk-popover wk-reference-picker' },
} as const

/** A searchable list behind a field, sized for what it lists. */
export function WorkersPicker<T extends string>({
  lists,
  ...props
}: Omit<SelectorProps<T>, 'className' | 'contentClassName'> & {
  lists: keyof typeof PICKER
}) {
  return <Selector {...props} {...PICKER[lists]} />
}

export function WorkersSelectTrigger({
  className,
  ...props
}: ComponentProps<typeof SelectTrigger> & {
  /** Layout only. */
  className?: string
}) {
  return (
    <SelectTrigger
      {...props}
      className={cn('wk-select wk-machine', className)}
    />
  )
}

/** The list portals out of the page, so it names the page's surface again. */
export function WorkersSelectContent(
  props: Omit<ComponentProps<typeof SelectContent>, 'className'>,
) {
  return <SelectContent {...props} className="wk-surface wk-popover" />
}

export function WorkersSelectItem(
  props: Omit<ComponentProps<typeof SelectItem>, 'className'>,
) {
  return <SelectItem {...props} className="wk-machine" />
}

/** What a search in the add dialog found: it scrolls in its own box. */
export function WorkersResults(
  props: Omit<ComponentProps<typeof List>, 'className'>,
) {
  return <List {...props} className="wk-results" />
}

/** Opens the checkouts whose folder has another name. */
export function CheckoutGroupButton(
  props: Omit<ComponentProps<typeof Button>, 'className'>,
) {
  return <Button {...props} className="wk-picker-group" />
}

/** The first field with an error, in words that wrap. */
export function ValidationJump(
  props: Omit<ComponentProps<typeof Button>, 'className'>,
) {
  return <Button {...props} className="wk-validation-jump" />
}

/** A command to take over, in words that wrap. */
export function CommandSuggestion(
  props: Omit<ComponentProps<typeof Button>, 'className'>,
) {
  return <Button {...props} className="wk-suggestion" />
}

/** A button that gives a little under the press. */
export function PressButton(
  props: Omit<ComponentProps<typeof Button>, 'className'>,
) {
  return <Button {...props} className="wk-press" />
}

/** The run command's row: tighter while the worker's context is compact. */
export function CommandField(
  props: Omit<ComponentProps<typeof SettingsField>, 'className'>,
) {
  return <SettingsField {...props} className="wk-command-field" />
}

/** An environment variable's row; a removed one is struck through. */
export function EnvironmentSettingsRow(
  props: Omit<ComponentProps<typeof SettingsRow>, 'className'>,
) {
  return <SettingsRow {...props} className="wk-env" />
}

/** A chord inside a primary button, in the button's own ink. */
export function PrimaryKeyCombo(
  props: Omit<ComponentProps<typeof KeyCombo>, 'className' | 'capClassName'>,
) {
  return (
    <KeyCombo
      {...props}
      capClassName="bg-transparent text-primary-foreground/80"
      className="[&>span]:text-primary-foreground/80"
    />
  )
}
