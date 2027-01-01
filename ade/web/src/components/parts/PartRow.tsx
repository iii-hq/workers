import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { usePart } from '@/hooks/use-part-choices'
import { hasPartRow, type PartKind, standsIn } from '@/lib/parts/part-kind'
import { SettingsRow } from '@/pages/Configuration/components/primitives'

/** Shown for a choice that isn't drawn here, so that every look, also the one
 *  that stands in, can be picked. No look has this key. */
const NOT_DRAWN = 'not-drawn'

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
  const view = usePart(kind)
  if (!hasPartRow(view)) return null
  const { offers, choice, wanted } = view
  const notDrawn = standsIn(view)
  const current = offers.find((offer) => offer.key === wanted)
  const options = offers.map(({ key, title, path, Preview }) => ({
    value: key,
    label: path ? `${title} (${path})` : title,
    Preview,
  }))
  if (notDrawn || !current) {
    const chosen = offers.find((offer) => offer.key === choice)
    options.push({
      value: notDrawn ? NOT_DRAWN : wanted,
      label: chosen
        ? `${chosen.title}${chosen.path ? ` (${chosen.path})` : ''}, not used here`
        : `${choice ?? wanted}, not running`,
      Preview: undefined,
    })
  }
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
          value={notDrawn ? NOT_DRAWN : wanted}
          onValueChange={(value) => {
            if (value !== NOT_DRAWN) kind.choose(value as string)
          }}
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
