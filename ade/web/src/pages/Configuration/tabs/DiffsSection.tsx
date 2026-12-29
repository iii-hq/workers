import {
  type DiffColorScheme,
  type DiffLayout,
  useDiffPrefs,
} from '@iii-workers/editor-prefs'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { Switch } from '@/components/shadcn/switch'
import {
  SettingsList,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const LAYOUTS: { value: DiffLayout; label: string }[] = [
  { value: 'stacked', label: 'Stacked' },
  { value: 'split', label: 'Split' },
]
const COLORS: { value: DiffColorScheme; label: string }[] = [
  { value: 'red-green', label: 'Red & green' },
  { value: 'blue-orange', label: 'Blue & orange' },
]

const FILES: { value: 'expanded' | 'collapsed'; label: string }[] = [
  { value: 'expanded', label: 'Expanded' },
  { value: 'collapsed', label: 'Collapsed' },
]

/** How every diff in the console looks. Rows and words follow T3 Code's. */
export function DiffsSection() {
  const [prefs, setPrefs] = useDiffPrefs()
  return (
    <SettingsSection
      id={GENERAL_ANCHOR.diffs}
      title="Diffs"
      description="For every diff, on this device."
    >
      <SettingsList>
        <SettingsRow
          id={GENERAL_ANCHOR.diffLayout}
          label="Diff layout"
          description="Show diffs stacked or side by side. A narrow place stacks them either way."
          control={
            <Choice
              label="Diff layout"
              value={prefs.diffLayout}
              items={LAYOUTS}
              onChange={(diffLayout) => setPrefs({ diffLayout })}
            />
          }
        />
        <SettingsRow
          id={GENERAL_ANCHOR.diffColors}
          label="Diff colors"
          description="Colors for added and removed lines, and for their counts."
          control={
            <Choice
              label="Diff colors"
              value={prefs.diffColorScheme}
              items={COLORS}
              onChange={(diffColorScheme) => setPrefs({ diffColorScheme })}
            >
              <span aria-hidden className="flex shrink-0 gap-1">
                <span className="size-2 rounded-full bg-current text-diff-deletion" />
                <span className="size-2 rounded-full bg-current text-diff-addition" />
              </span>
            </Choice>
          }
        />
        <SettingsRow
          id={GENERAL_ANCHOR.diffWhitespace}
          label="Hide whitespace changes"
          description="Leaves out lines where only spaces, tabs or line ends changed. In Python and YAML the indent can be the change."
          layout="inline"
          control={
            <Switch
              aria-label="Hide whitespace changes"
              checked={prefs.diffIgnoreWhitespace}
              onCheckedChange={(diffIgnoreWhitespace) =>
                setPrefs({ diffIgnoreWhitespace })
              }
            />
          }
        />
        <SettingsRow
          id={GENERAL_ANCHOR.diffFiles}
          label="Default diff file state"
          description="Start with files expanded or collapsed on the Code tab of a pull request."
          control={
            <Choice
              label="Default diff file state"
              value={prefs.diffFilesCollapsed ? 'collapsed' : 'expanded'}
              items={FILES}
              onChange={(state) =>
                setPrefs({ diffFilesCollapsed: state === 'collapsed' })
              }
            />
          }
        />
      </SettingsList>
    </SettingsSection>
  )
}

function Choice<T extends string>({
  label,
  value,
  items,
  onChange,
  children,
}: {
  label: string
  value: T
  items: { value: T; label: string }[]
  onChange(value: T): void
  children?: React.ReactNode
}) {
  return (
    <Select<T>
      items={items}
      value={value}
      onValueChange={(next) => {
        if (next) onChange(next)
      }}
    >
      <SelectTrigger aria-label={label} className="min-w-40">
        {children}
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
  )
}
