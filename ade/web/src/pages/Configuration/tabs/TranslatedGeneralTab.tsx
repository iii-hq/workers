import '@/i18n/initialize'
import type { ComponentProps } from 'react'
import { LanguageProvider } from '@/i18n/LanguageProvider'
import { ConsoleSettingsTab } from './ConsoleSettingsTab'

export { startLanguage } from '@/i18n/language'

export function TranslatedGeneralTab(
  props: ComponentProps<typeof ConsoleSettingsTab>,
) {
  return (
    <LanguageProvider>
      <ConsoleSettingsTab {...props} />
    </LanguageProvider>
  )
}
