// From T3 Code (MIT), see ade/NOTICE.
import { Menu as MenuPrimitive } from '@base-ui/react/menu'
import { type IconComponent, Search } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from '@/components/shadcn/input-group'
import {
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from '@/components/ui/DropdownMenu'
import type { WorkerSource } from '../api/queries'
import type { Option } from './options'
import { type Ability, lacking } from './view'

const or = new Intl.ListFormat('en', { type: 'disjunction' })

/** Icon, name, and under it why it can't be used, or for whom it doesn't count. */
export function MenuText({
  Icon,
  label,
  note,
  value,
}: {
  Icon?: IconComponent
  label: string
  note?: string
  value?: ReactNode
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
      {value ? (
        <span className="max-w-32 min-w-0 truncate text-xs text-ink-faint">
          {value}
        </span>
      ) : null}
    </span>
  )
}

/** Greyed out when no source can do it, never gone. */
export function abilityNote(
  sources: readonly WorkerSource[],
  ability: Ability | undefined,
): { disabled: boolean; note?: string } {
  if (!ability) return { disabled: false }
  const { everywhere, names } = lacking(sources, ability)
  if (names.length === 0) return { disabled: false }
  return everywhere
    ? { disabled: true, note: `${or.format(names)} can’t do this` }
    : { disabled: false, note: `Not on ${or.format(names)}` }
}

function RadioRow({
  option,
  sources,
}: {
  option: Option
  sources: readonly WorkerSource[]
}) {
  const { disabled, note } = abilityNote(sources, option.needs)
  return (
    <DropdownMenuRadioItem value={option.value} disabled={disabled}>
      <MenuText Icon={option.Icon} label={option.label} note={note} />
    </DropdownMenuRadioItem>
  )
}

export function RadioRows<Value extends string>({
  value,
  options,
  sources,
  onChange,
}: {
  /** `null`: none of them. */
  value: Value | null
  options: readonly Option<Value>[]
  sources: readonly WorkerSource[]
  onChange: (value: Value) => void
}) {
  return (
    <DropdownMenuRadioGroup
      value={value ?? ''}
      onValueChange={(next: Value) => {
        if (next !== value) onChange(next)
      }}
    >
      {options.map((option) => (
        <RadioRow key={option.value} option={option} sources={sources} />
      ))}
    </DropdownMenuRadioGroup>
  )
}

/** A row that opens its values beside it; grey when nobody can filter by it. */
export function RadioSubmenu<Value extends string>({
  label,
  value,
  options,
  sources,
  needs,
  onChange,
}: {
  label: string
  value: Value | null
  options: readonly Option<Value>[]
  sources: readonly WorkerSource[]
  needs?: Ability
  onChange: (value: Value) => void
}) {
  const { disabled, note } = abilityNote(sources, needs)
  const current = options.find((option) => option.value === value) ?? options[0]
  if (disabled)
    return (
      <DropdownMenuItem disabled>
        <MenuText Icon={current.Icon} label={label} note={note} />
      </DropdownMenuItem>
    )
  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger>
        <MenuText
          Icon={current.Icon}
          label={label}
          note={note}
          value={value === null ? undefined : current.label}
        />
      </DropdownMenuSubTrigger>
      <DropdownMenuSubContent>
        <RadioRows
          value={value}
          options={options}
          sources={sources}
          onChange={onChange}
        />
      </DropdownMenuSubContent>
    </DropdownMenuSub>
  )
}

/** The search box of a menu; the menu needs a `FilterProvider` around it. */
export function MenuSearch({ label }: { label: string }) {
  return (
    <InputGroup className="mb-1 h-control-md">
      <InputGroupAddon>
        <Search aria-hidden />
      </InputGroupAddon>
      <MenuPrimitive.Input
        aria-label={label}
        placeholder={label}
        render={<InputGroupInput />}
      />
    </InputGroup>
  )
}
