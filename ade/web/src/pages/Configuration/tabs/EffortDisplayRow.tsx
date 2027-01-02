import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  chooseEffortDisplay,
  type EffortDisplay,
  useEffortDisplay,
} from '@/hooks/use-effort-display'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const items = [
  { value: 'word', label: 'Word' },
  { value: 'bars', label: 'Bars' },
] as const

export function EffortDisplayRow() {
  const { display, failed } = useEffortDisplay()
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.effortDisplay}
      label="Effort display"
      description={
        failed ? (
          <span role="alert">Not saved on the engine</span>
        ) : (
          'Show the effort beside the model as its name, such as High, or as bars.'
        )
      }
      control={
        <Select<EffortDisplay>
          items={items}
          value={display}
          onValueChange={(next) => {
            if (next) chooseEffortDisplay(next)
          }}
        >
          <SelectTrigger aria-label="Effort display" className="min-w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            {items.map((item) => (
              <SelectItem key={item.value} value={item.value}>
                {item.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  )
}
