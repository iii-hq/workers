/*
 * The Letters tab of T3 Code's project icon picker
 * (`ProjectIconPickerDialog.tsx`), without its colours: a project has its
 * colour already.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { type KeyboardEvent, useId } from 'react'
import { Input } from '@/components/shadcn/input'
import { projectLetters } from '@/lib/project-monogram'
import { cn } from '@/lib/utils'

export function ProjectLettersPane({
  letters,
  onLettersChange,
  onKeyDown,
}: {
  readonly letters: string
  readonly onLettersChange: (letters: string) => void
  readonly onKeyDown: (event: KeyboardEvent<HTMLInputElement>) => void
}) {
  const id = useId()
  const valid = projectLetters(letters) !== null
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-xs font-medium text-muted-foreground">
        Letters
      </label>
      <Input
        id={id}
        value={letters}
        className="w-28"
        onChange={(event) => onLettersChange(event.currentTarget.value)}
        onKeyDown={onKeyDown}
        aria-describedby={`${id}-hint`}
        aria-invalid={!valid}
        autoComplete="off"
      />
      <p
        id={`${id}-hint`}
        className={cn(
          'text-xs',
          valid ? 'text-muted-foreground' : 'text-alert',
        )}
      >
        One or two letters or numbers.
      </p>
    </div>
  )
}
