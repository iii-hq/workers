import { useId } from 'react'
import { Label } from '@/components/shadcn/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import type { ItemAction } from '../types'

type ActionChoice = NonNullable<ItemAction['choices']>[number]

/** One of the ways an action can go, each with its own part of the input. */
export function ChoiceField({
  label,
  choices,
  value,
  onChange,
}: {
  label: string
  choices: readonly ActionChoice[]
  value: string | undefined
  onChange: (id: string) => void
}) {
  const id = useId()
  return (
    <div className="space-y-1.5">
      <Label htmlFor={id}>{label}</Label>
      <Select
        items={choices.map((one) => ({ value: one.id, label: one.name }))}
        value={value ?? null}
        onValueChange={(next) => {
          if (next) onChange(next)
        }}
      >
        <SelectTrigger id={id} className="w-full">
          <SelectValue placeholder="Choose…" />
        </SelectTrigger>
        <SelectContent>
          {choices.map((one) => (
            <SelectItem key={one.id} value={one.id} disabled={!!one.blocked}>
              {one.name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      {choices.map((one) =>
        one.blocked ? (
          <p key={one.id} className="text-xs text-ink-faint wrap-anywhere">
            {one.name}: {one.blocked.why}
          </p>
        ) : null,
      )}
    </div>
  )
}
