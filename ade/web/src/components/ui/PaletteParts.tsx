/**
 * The command palette's parts: its field, its rows and its key caps. They
 * are the shared input group, item and key cap in the palette's one look, so
 * the palette itself says what is in a row and never how a row looks.
 */

import type { ComponentProps } from 'react'
import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupInput,
  InputGroupText,
} from '@/components/shadcn/input-group'
import { Item, ItemContent, ItemMedia } from '@/components/shadcn/item'
import { cn } from '@/lib/utils'
import { Kbd } from './Kbd'
import { KeyCombo } from './KeyCombo'
import { Pressable } from './Pressable'

// viewport: phone chrome — the sm and md utilities here are the console's
// phone-vs-desktop presentation (touch sizes, 16px text), not pane layout;
// see viewport-breakpoint-conformance.test.ts.

/** Flat key caps: a hairline box, no fill and no shadow, so a row's
 *  shortcut reads as a label, not a button. */
const CAP =
  'h-5 min-w-5 rounded-sm border border-border bg-transparent px-1 font-inter text-meta font-medium text-muted-foreground shadow-none'

/** The field on top of the card. Its focus ring is off (the whole card is
 *  the field): left on, the 3px ring was clipped to a heavy grey bar under
 *  the input. */
export function PaletteField(props: ComponentProps<'div'>) {
  return (
    <InputGroup
      {...props}
      className="h-14 shrink-0 rounded-none border-0 border-b border-border bg-transparent pr-1 pl-4 shadow-none! has-[[data-slot=input-group-control]:focus-visible]:border-border has-[[data-slot=input-group-control]:focus-visible]:ring-0 sm:pr-4 dark:bg-transparent"
    />
  )
}

/** What stands before the field's text (the magnifier, the mode), or, with
 *  `end`, behind it. */
export function PaletteFieldSide({
  end = false,
  ...props
}: ComponentProps<'div'> & { end?: boolean }) {
  return (
    <InputGroupAddon
      {...props}
      align={end ? 'inline-end' : 'inline-start'}
      className={end ? 'pr-0' : 'pl-0'}
    />
  )
}

/** The mode a typed prefix chose, as a chip in the field. */
export function PaletteScope(props: ComponentProps<'span'>) {
  return (
    <InputGroupText
      {...props}
      className="h-6 rounded-md bg-muted px-1.5 text-xs font-medium"
    />
  )
}

/** The field's text: 16px at every width. Under that iOS Safari zooms the
 *  page on focus, which strands a fixed overlay off screen. */
export function PaletteInput(props: ComponentProps<'input'>) {
  return (
    <InputGroupInput
      {...props}
      className="h-14 pr-0 pl-2.5 text-base text-foreground caret-foreground md:text-base"
    />
  )
}

/** The way out on a phone, which has no Escape. */
export function PaletteClose(props: ComponentProps<typeof InputGroupButton>) {
  return (
    <InputGroupButton
      {...props}
      size="icon-sm"
      className="size-12 text-muted-foreground hover:text-foreground sm:hidden"
    />
  )
}

/** One flat key cap. `strong` is full ink, `mono` a typed character. */
export function PaletteCap({
  strong = false,
  mono = false,
  className,
  ...props
}: ComponentProps<typeof Kbd> & {
  strong?: boolean
  mono?: boolean
  /** Layout only (when it shows, shrink). */
  className?: string
}) {
  return (
    <Kbd
      {...props}
      className={cn(
        CAP,
        strong && 'text-foreground',
        mono && 'font-mono',
        className,
      )}
    />
  )
}

/** A chord in flat caps, for the footer. */
export function PaletteKeys(
  props: Omit<ComponentProps<typeof KeyCombo>, 'className' | 'capClassName'>,
) {
  return <KeyCombo {...props} capClassName={CAP} />
}

/** A row. One highlight only: the pointer moves the pick, so a row never
 *  paints its own hover beside the keyboard's pick. */
export function PaletteRow({
  selected,
  ...props
}: Omit<ComponentProps<typeof Item>, 'className' | 'render'> & {
  selected: boolean
}) {
  return (
    <Item
      {...props}
      render={<Pressable />}
      data-selected={selected || undefined}
      className={cn(
        'min-h-12 scroll-my-1.5 gap-3 px-2.5 py-0 text-left transition-none sm:min-h-10',
        selected && 'bg-surface-hover',
      )}
    />
  )
}

/** The glyph's tile: a hairline square, so rows read as a column of objects
 *  rather than a ragged edge of bare icons. The picked row's takes the same
 *  neutral highlight a menu item takes, on the palette's own surface. */
export function PaletteTile({
  selected,
  ...props
}: Omit<ComponentProps<typeof ItemMedia>, 'className'> & {
  selected: boolean
}) {
  return (
    <ItemMedia
      {...props}
      className={cn(
        'relative flex size-7 shrink-0 items-center justify-center rounded-md border transition-colors duration-[var(--motion-duration-control)]',
        selected
          ? 'border-border bg-popover text-foreground'
          : 'border-border bg-card text-muted-foreground',
      )}
    />
  )
}

/** A row's words: the title and its detail on one line, or, with `stacked`,
 *  the title over the line that matched. The margin keeps rows further apart
 *  than a row's own two lines, so a snippet never reads as the next row's. */
export function PaletteWords({
  stacked = false,
  ...props
}: Omit<ComponentProps<typeof ItemContent>, 'className'> & {
  stacked?: boolean
}) {
  return (
    <ItemContent
      {...props}
      className={
        stacked
          ? 'my-2 min-w-0 flex-1'
          : 'min-w-0 flex-1 flex-row items-baseline gap-2'
      }
    />
  )
}
