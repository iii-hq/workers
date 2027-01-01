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
/** Nothing of its own: the part follows the style. No look has this key. */
const FROM_STYLE = 'from-style'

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
  const { offers, choice, fromStyle, wanted, asked } = view
  const notDrawn = standsIn(view)
  const current = offers.find((offer) => offer.key === wanted)
  const options = offers.map(({ key, title, path, Preview }) => ({
    value: key,
    label: path ? `${title} (${path})` : title,
    Preview,
  }))
  if (notDrawn || !current) {
    const chosen = offers.find((offer) => offer.key === asked)
    options.push({
      value: notDrawn ? NOT_DRAWN : wanted,
      label: chosen
        ? `${chosen.title}${chosen.path ? ` (${chosen.path})` : ''}, not used here`
        : `${asked}, not running`,
      Preview: undefined,
    })
  }
  if (fromStyle !== null) {
    const title = offers.find((offer) => offer.key === fromStyle)?.title
    options.unshift({
      value: FROM_STYLE,
      label: `As the style has it: ${title ?? fromStyle}`,
      Preview: undefined,
    })
  }
  const followsStyle = choice === null && fromStyle !== null && !notDrawn
  const value = notDrawn ? NOT_DRAWN : followsStyle ? FROM_STYLE : wanted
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
          value={value}
          onValueChange={(next) => {
            if (next === FROM_STYLE) kind.choose(null)
            else if (next !== NOT_DRAWN) kind.choose(next as string)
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
