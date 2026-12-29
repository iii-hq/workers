import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { usePart } from '@/hooks/use-part-choices'
import type { PartKind } from '@/lib/parts/part-kind'
import { SettingsRow } from '@/pages/Configuration/components/primitives'

/** Which look a part has. Hidden while there is nothing to choose. */
export function PartRow({
  kind,
  id,
  label,
  description,
}: {
  kind: PartKind
  id: string
  label: string
  description: string
}) {
  const { offers, wanted } = usePart(kind)
  const current = offers.find((offer) => offer.key === wanted)
  if (offers.length < 2 && current) return null
  const options = offers.map(({ key, title, path, Preview }) => ({
    value: key,
    label: path ? `${title} (${path})` : title,
    Preview,
  }))
  if (!current)
    options.push({
      value: wanted,
      label: `${wanted}, not running`,
      Preview: undefined,
    })
  return (
    <SettingsRow
      id={id}
      label={label}
      description={
        [current?.description, current?.path && `From ${current.path}.`]
          .filter(Boolean)
          .join(' ') || description
      }
      control={
        <Select
          value={wanted}
          onValueChange={(value) => kind.choose(value as string)}
          items={options}
        >
          <SelectTrigger aria-label={label} className="min-w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent
            align="end"
            className="w-auto min-w-(--anchor-width) max-w-(--available-width)"
          >
            {options.map(({ value, label, Preview }) => (
              <SelectItem key={value} value={value}>
                {Preview ? <Preview /> : null}
                <span className="whitespace-normal wrap-anywhere">{label}</span>
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  )
}
