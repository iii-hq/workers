import { useId } from 'react'
import { Checkbox } from '@/components/shadcn/checkbox'
import { Input } from '@/components/shadcn/input'
import { Label } from '@/components/shadcn/label'
import { RadioGroup, RadioGroupItem } from '@/components/shadcn/radio-group'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { Textarea } from '@/components/shadcn/textarea'
import type { ChoicesRequest, Need } from '../types'
import { answersOf } from './allowed-actions'
import { ChoicePicker } from './ChoicePicker'

const FROM_CHOICES: Partial<
  Record<NonNullable<Need['of']>, ChoicesRequest['field']>
> = {
  people: 'assignee',
  person: 'assignee',
  labels: 'label',
  milestone: 'milestone',
}

/** One thing an action needs before it can be done. */
export function ActionField({
  need,
  names,
  value,
  onChange,
}: {
  need: Need
  /** What the values are called. */
  names?: { id: string; name: string }[]
  value: unknown
  onChange: (value: unknown) => void
}) {
  const { name, required, values, of } = need
  const id = useId()
  const answers = answersOf(need)
  const label = required ? name : `${name} (optional)`
  const from = of ? FROM_CHOICES[of] : undefined

  if (answers)
    return (
      <div className="space-y-1.5">
        <span id={id} className="text-sm font-medium">
          {label}
        </span>
        <RadioGroup
          aria-labelledby={id}
          aria-required={required}
          value={value === undefined ? null : String(value)}
          onValueChange={(next) =>
            onChange(answers.find((one) => String(one.id) === next)?.id)
          }
        >
          {answers.map((one) => (
            <Label key={String(one.id)}>
              <RadioGroupItem value={String(one.id)} />
              {one.name}
            </Label>
          ))}
        </RadioGroup>
      </div>
    )
  if (of === 'boolean')
    return (
      <Label htmlFor={id}>
        <Checkbox
          id={id}
          checked={value === true}
          onCheckedChange={(checked) => onChange(checked)}
        />
        {name}
      </Label>
    )
  if (from) {
    const several = of === 'people' || of === 'labels'
    const picked = several ? ((value as string[]) ?? []) : value ? [value] : []
    return (
      <div className="flex min-w-0 items-center gap-2 text-sm">
        <span className="font-medium">{label}</span>
        <ChoicePicker
          label={name}
          field={from}
          isPicked={(choice) => picked.includes(choice.id)}
          onPick={(choice) => {
            const without = picked.filter((one) => one !== choice.id)
            if (several)
              onChange(
                without.length < picked.length
                  ? without
                  : [...picked, choice.id],
              )
            else onChange(picked.includes(choice.id) ? undefined : choice.id)
          }}
        />
        <span className="min-w-0 truncate text-xs text-ink-faint">
          {picked.join(', ') || 'None'}
        </span>
      </div>
    )
  }
  if (values) {
    const items = values
      .filter((one) => typeof one === 'string')
      .map((one) => ({
        value: one,
        label: names?.find((entry) => entry.id === one)?.name ?? one,
      }))
    return (
      <div className="space-y-1.5">
        <Label htmlFor={id}>{label}</Label>
        <Select
          items={items}
          value={(value as string | undefined) ?? null}
          onValueChange={(next) => onChange(next ?? undefined)}
        >
          <SelectTrigger id={id} className="w-full">
            <SelectValue placeholder="Choose…" />
          </SelectTrigger>
          <SelectContent>
            {items.map((item) => (
              <SelectItem key={item.value} value={item.value}>
                {item.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
    )
  }
  if (of === 'date')
    return (
      <div className="space-y-1.5">
        <Label htmlFor={id}>{label}</Label>
        <Input
          id={id}
          type="date"
          required={required}
          value={(value as string | undefined) ?? ''}
          onChange={(event) => onChange(event.target.value || undefined)}
        />
      </div>
    )
  if (of === 'number')
    return (
      <div className="space-y-1.5">
        <Label htmlFor={id}>{label}</Label>
        <Input
          id={id}
          type="number"
          required={required}
          value={(value as number | undefined) ?? ''}
          onChange={(event) =>
            onChange(
              event.target.value ? Number(event.target.value) : undefined,
            )
          }
        />
      </div>
    )
  return (
    <div className="space-y-1.5">
      <Label htmlFor={id}>{label}</Label>
      <Textarea
        id={id}
        dir="auto"
        rows={1}
        required={required}
        className="min-h-9 max-h-60"
        value={(value as string | undefined) ?? ''}
        onChange={(event) => onChange(event.target.value)}
      />
    </div>
  )
}
