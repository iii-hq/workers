// From T3 Code (MIT), see ade/NOTICE.
import type { IconComponent } from '@iii-workers/icons'
import {
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
} from '@/components/ui/DropdownMenu'
import type { Option } from './options'

/** Icon, name, and under it what else there is to say. */
export function MenuText({
  Icon,
  label,
  note,
}: {
  Icon?: IconComponent
  label: string
  note?: string
}) {
  return (
    <span className="flex min-w-0 flex-1 items-center gap-2">
      {Icon ? <Icon aria-hidden className="size-4 shrink-0" /> : null}
      <span className="flex min-w-0 flex-1 flex-col">
        <span dir="auto" className="truncate">
          {label}
        </span>
        {note ? <span className="text-xs text-ink-faint">{note}</span> : null}
      </span>
    </span>
  )
}

export function RadioRows<Value extends string>({
  value,
  options,
  onChange,
}: {
  value: Value
  options: readonly Option<Value>[]
  onChange: (value: Value) => void
}) {
  return (
    <DropdownMenuRadioGroup
      value={value}
      onValueChange={(next: Value) => {
        if (next !== value) onChange(next)
      }}
    >
      {options.map(({ value: one, label, Icon }) => (
        <DropdownMenuRadioItem key={one} value={one}>
          <MenuText Icon={Icon} label={label} />
        </DropdownMenuRadioItem>
      ))}
    </DropdownMenuRadioGroup>
  )
}
