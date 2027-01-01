import { cn } from '@/lib/utils'

/**
 * Something that stands for a thing inside a sentence: a mention, a command, a
 * file. The same in the draft and in the message it becomes.
 */
export function pillClass({
  selected,
  clickable,
}: {
  /** Picked in the draft: Backspace takes it out. */
  selected?: boolean
  clickable?: boolean
}): string {
  return cn(
    'my-0.75 inline-flex h-6 max-w-full min-w-0 items-center gap-1.25 overflow-hidden rounded-sm pr-1.75 pl-1.5 align-middle font-inter text-sm leading-none text-ink select-none transition-colors',
    selected ? 'bg-foreground/20' : 'bg-foreground/7',
    clickable && 'cursor-pointer',
  )
}
