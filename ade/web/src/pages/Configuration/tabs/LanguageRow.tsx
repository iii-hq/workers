import { T, useGT } from 'gt-react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  LANGUAGES,
  type LanguagePreference,
  saveLanguagePreference,
  useLanguageFailed,
  useLanguagePreference,
  useShownLanguage,
} from '@/i18n/language'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

export function LanguageRow() {
  const gt = useGT()
  const language = useLanguagePreference()
  const shown = useShownLanguage()
  const failed = useLanguageFailed()
  const items = [
    { value: 'system', label: gt({ context: 'follow the device' })`System` },
    ...LANGUAGES,
  ]
  const label = gt`Language`
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.language}
      label={label}
      description={gt`On this device. So far most of this page is translated, and nothing else.`}
      meta={
        failed ? (
          <span role="status">
            <T>
              The chosen language could not be loaded. Reload the page to try
              again.
            </T>
          </span>
        ) : undefined
      }
      control={
        <Select<string>
          items={items}
          value={language}
          onValueChange={(next) => {
            if (next) saveLanguagePreference(next as LanguagePreference)
          }}
        >
          <SelectTrigger aria-label={label} className="min-w-40">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end" lang={shown}>
            {items.map((item) => (
              <SelectItem
                key={item.value}
                value={item.value}
                lang={item.value === 'system' ? undefined : item.value}
              >
                {item.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  )
}
