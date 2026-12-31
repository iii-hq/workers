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
import { useMediaQuery } from '@/hooks/use-media-query'
import {
  type AppearancePrefs,
  type ChatWidth,
  type Contrast,
  DEFAULT_APPEARANCE,
  drawnMenuOpacity,
  FORCED_COLORS_QUERY,
  LESS_TRANSPARENCY_QUERY,
  MAX_MENU_OPACITY,
  MAX_PANEL_MS,
  MENU_OPACITY_STEP,
  MIN_MENU_OPACITY,
  MORE_CONTRAST_QUERY,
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
const opacityText = (share: number) =>
  share === MAX_MENU_OPACITY ? 'Solid' : `${share} %`

/** From here on a menu's quiet text keeps 4.5 to 1 over a chat with text, code
 *  and a table, measured in light and dark. At 80 it is 4.46 in light. Over a
 *  picture it can be less at any value but solid. */
const READS_FROM = 85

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

function SliderRow({
  field,
  anchor,
  label,
  description,
  min = 0,
  max,
  step,
  value,
  text,
}: {
  field: 'panelMs' | 'menuOpacity'
  anchor: string
  label: string
  description: string
  min?: number
  max: number
  step: number
  value: number
  /** The value in words. */
  text: (value: number) => string
}) {
  return (
    <SettingsRow
      id={anchor}
      label={label}
      description={description}
      control={
        <div className="flex items-center gap-2">
          <ResetButton
            label={label.toLowerCase()}
            field={field}
            value={value}
          />
          {/* The slider fills its place, whatever width it is given. */}
          <div className="w-32 shrink-0">
            <Slider
              aria-label={label}
              value={[value]}
              min={min}
              max={max}
              step={step}
              largeStep={step * 5}
              getAriaValueText={(_, now) => text(now)}
              onValueChange={(next) =>
                writeAppearance({
                  [field]: Array.isArray(next) ? next[0] : next,
                })
              }
            />
          </div>
          <output className="w-14 text-right text-sm tabular-nums text-muted-foreground">
            {text(value)}
          </output>
        </div>
      }
    />
  )
}

/** Contrast, chat width, panel speed, menus and formulas: this device's, like the theme. */
export function AppearanceRows() {
  const [{ chatWidth, contrast, panelMs, menuOpacity, math }] = useAppearance()
  const asks: Record<string, boolean> = {
    [MORE_CONTRAST_QUERY]: useMediaQuery(MORE_CONTRAST_QUERY),
    [LESS_TRANSPARENCY_QUERY]: useMediaQuery(LESS_TRANSPARENCY_QUERY),
    [FORCED_COLORS_QUERY]: useMediaQuery(FORCED_COLORS_QUERY),
  }
  // The same whatever is chosen, so it says why the slider does nothing.
  const keptSolid =
    drawnMenuOpacity(
      { contrast, menuOpacity: MIN_MENU_OPACITY },
      (query) => asks[query],
    ) === MAX_MENU_OPACITY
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
      <SliderRow
        field="panelMs"
        anchor={GENERAL_ANCHOR.panelSpeed}
        label="Panel animation"
        description="How long panels take to open. Always off when your device asks for less motion."
        max={MAX_PANEL_MS}
        step={PANEL_MS_STEP}
        value={panelMs}
        text={speedText}
      />
      <SliderRow
        field="menuOpacity"
        anchor={GENERAL_ANCHOR.menuOpacity}
        label="Menu opacity"
        description={
          keptSolid
            ? 'Menus are solid now, because of more contrast, your device or your browser.'
            : menuOpacity < READS_FROM
              ? 'Lower lets the page shine through menus. At this value, quiet text can be hard to read.'
              : 'Lower lets the page shine through menus.'
        }
        min={MIN_MENU_OPACITY}
        max={MAX_MENU_OPACITY}
        step={MENU_OPACITY_STEP}
        value={menuOpacity}
        text={opacityText}
      />
      <SettingsRow
        id={GENERAL_ANCHOR.math}
        label="Math formulas"
        description="Draw LaTeX such as $x^2$ as a formula in replies."
        control={
          <div className="flex items-center gap-2">
            <ResetButton label="math formulas" field="math" value={math} />
            <Switch
              aria-label="Math formulas"
              checked={math}
              onCheckedChange={(checked) => writeAppearance({ math: checked })}
            />
          </div>
        }
      />
    </>
  )
}
