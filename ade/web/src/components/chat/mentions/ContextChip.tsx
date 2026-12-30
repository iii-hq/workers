import {
  type ComponentPropsWithoutRef,
  createContext,
  type Ref,
  useContext,
} from 'react'
import { shortName } from '@/lib/file-label'
import { cn } from '@/lib/utils'
import type { MentionColor } from './appearance'
import './context-chip.css'

export type ChipKind = 'file' | 'skill' | 'function' | MentionColor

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

/** The names the text around uses for more than one file (`sharedNames`). */
export const SharedNames = createContext('')

/** A file's short name. The rest of its path isn't drawn, but is read out and
    copied with it. */
export function FileName({ path }: { path: string }) {
  const { before, name, after } = shortName(path, useContext(SharedNames))
  return (
    <ContextChipLabel>
      {before ? <span className="context-chip__path">{before}</span> : null}
      {name}
      {after ? <span className="context-chip__path">{after}</span> : null}
    </ContextChipLabel>
  )
}
