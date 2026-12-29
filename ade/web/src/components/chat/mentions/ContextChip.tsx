import type { ComponentPropsWithoutRef, Ref } from 'react'
import { cn } from '@/lib/utils'
import type { MentionColor } from './appearance'
import './context-chip.css'

export type ChipKind = 'file' | 'skill' | 'function' | 'secret' | MentionColor

/** The classes and the kind of a chip, for an element that is already there. */
export function contextChip(kind: ChipKind, selected = false) {
  return {
    className: 'context-chip',
    'data-kind': kind,
    'data-selected': selected ? '' : undefined,
  }
}

/** A file, a skill, a function or a chat, named in the middle of a sentence. */
export function ContextChip({
  kind,
  selected,
  className,
  ...rest
}: ComponentPropsWithoutRef<'span'> & {
  kind: ChipKind
  selected?: boolean
  ref?: Ref<HTMLSpanElement>
}) {
  const chip = contextChip(kind, selected)
  return <span {...rest} {...chip} className={cn(chip.className, className)} />
}

export function ContextChipLabel({
  className,
  ...rest
}: ComponentPropsWithoutRef<'span'>) {
  return <span {...rest} className={cn('context-chip__label', className)} />
}
