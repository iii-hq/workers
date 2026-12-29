import { GTProvider, useLocale } from 'gt-react'
import { type ReactNode, useEffect } from 'react'
import { SOURCE } from './language'

/**
 * The library puts the chosen language on `<html>`, in a layout effect. Most
 * of the console is still English, so `<html>` says that again right after,
 * and the translated parts carry their own `lang` (`useShownLanguage`).
 */
function DocumentStaysEnglish() {
  const locale = useLocale()
  // biome-ignore lint/correctness/useExhaustiveDependencies: the library writes it with every change of the language
  useEffect(() => {
    document.documentElement.lang = SOURCE
  }, [locale])
  return null
}

/** Around everything that shows a translated text, in tests too. */
export function LanguageProvider({ children }: { children: ReactNode }) {
  return (
    <GTProvider>
      <DocumentStaysEnglish />
      {children}
    </GTProvider>
  )
}
