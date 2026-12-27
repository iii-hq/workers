import { RotateCcw } from '@iii-workers/icons'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { Slider } from '@/components/shadcn/slider'
import { Switch } from '@/components/shadcn/switch'
import { IconButton } from '@/components/ui/IconButton'
import {
  type AppearancePrefs,
  type ChatWidth,
  type Contrast,
  DEFAULT_APPEARANCE,
  MAX_PANEL_MS,
  PANEL_MS_STEP,
  useAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const CONTRASTS: { value: Contrast; label: string }[] = [
  { value: 'system', label: 'System' },
  { value: 'softer', label: 'Softer' },
  { value: 'standard', label: 'Standard' },
  { value: 'more', label: 'More' },
]

const CHAT_WIDTHS: { value: ChatWidth; label: string }[] = [
  { value: 'comfortable', label: 'Comfortable' },
  { value: 'wide', label: 'Wide' },
  { value: 'full', label: 'Full' },
]

const speedText = (ms: number) => (ms === 0 ? 'Off' : `${ms} ms`)

/** Back to iii's own value; there only while something else is chosen. */
function ResetButton({
  label,
  field,
  value,
}: {
  label: string
  field: keyof AppearancePrefs
  value: AppearancePrefs[keyof AppearancePrefs]
}) {
  if (value === DEFAULT_APPEARANCE[field]) return null
  return (
    <IconButton
      label={`Reset ${label}`}
      onClick={() => writeAppearance({ [field]: DEFAULT_APPEARANCE[field] })}
    >
      <RotateCcw aria-hidden />
    </IconButton>
  )
}

function ChoiceRow<K extends 'chatWidth' | 'contrast'>({
  field,
  label,
  description,
  items,
  value,
}: {
  field: K
  label: string
  description: string
  items: { value: AppearancePrefs[K]; label: string }[]
  value: AppearancePrefs[K]
}) {
  return (
    <SettingsRow
      id={GENERAL_ANCHOR[field]}
      label={label}
      description={description}
      control={
        <div className="flex items-center gap-2">
          <ResetButton
            label={label.toLowerCase()}
            field={field}
            value={value}
          />
          <Select<AppearancePrefs[K]>
            items={items}
            value={value}
            onValueChange={(next) => {
              if (next) writeAppearance({ [field]: next })
            }}
          >
            <SelectTrigger aria-label={label} className="min-w-40">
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
        </div>
      }
    />
  )
}

/** Contrast, widths and panel speed: this device's, like the theme. */
export function AppearanceRows() {
  const [{ chatWidth, contrast, panelMs, sharedPanelWidth }] = useAppearance()
  return (
    <>
      <ChoiceRow
        field="contrast"
        label="Contrast"
        description="System follows your device."
        items={CONTRASTS}
        value={contrast}
      />
      <ChoiceRow
        field="chatWidth"
        label="Chat width"
        description="How wide messages and the composer can grow."
        items={CHAT_WIDTHS}
        value={chatWidth}
      />
      <SettingsRow
        id={GENERAL_ANCHOR.sharedPanelWidth}
        label="Shared panel width"
        description="Use one side panel width in every chat. When off, each chat keeps its own width."
        layout="inline"
        control={
          <div className="flex items-center gap-2">
            <ResetButton
              label="shared panel width"
              field="sharedPanelWidth"
              value={sharedPanelWidth}
            />
            <Switch
              aria-label="Shared panel width"
              checked={sharedPanelWidth}
              onCheckedChange={(checked) =>
                writeAppearance({ sharedPanelWidth: checked })
              }
            />
          </div>
        }
      />
      <SettingsRow
        id={GENERAL_ANCHOR.panelSpeed}
        label="Panel animation"
        description="How long panels take to open. Always off when your device asks for less motion."
        control={
          <div className="flex items-center gap-2">
            <ResetButton
              label="panel animation"
              field="panelMs"
              value={panelMs}
            />
            {/* The slider fills its place, whatever width it is given. */}
            <div className="w-32 shrink-0">
              <Slider
                aria-label="Panel animation"
                value={[panelMs]}
                min={0}
                max={MAX_PANEL_MS}
                step={PANEL_MS_STEP}
                largeStep={PANEL_MS_STEP * 5}
                getAriaValueText={(_, ms) => speedText(ms)}
                onValueChange={(next) =>
                  writeAppearance({
                    panelMs: Array.isArray(next) ? next[0] : next,
                  })
                }
              />
            </div>
            <output className="w-14 text-right text-sm tabular-nums text-muted-foreground">
              {speedText(panelMs)}
            </output>
          </div>
        }
      />
    </>
  )
}
