import { setLocale } from 'gt-react'
import { useSyncExternalStore } from 'react'
import config from '../../gt.config.json'

/**
 * The language of the console's own texts, per browser like the theme.
 * English is what the source says: it needs no file, and it is what shows
 * wherever a language has no translation yet.
 */
export const SOURCE = config.defaultLocale

/** Each in its own words: who needs it must be able to read it. */
export const LANGUAGES = [
  // eslint-disable-next-line console/no-untranslated-copy -- see above
  { value: 'en', label: 'English' },
  // eslint-disable-next-line console/no-untranslated-copy -- see above
  { value: 'de', label: 'Deutsch' },
] as const

type Language = (typeof LANGUAGES)[number]['value']
export type LanguagePreference = Language | 'system'

const KEY = 'iii-language'
const CHANGE_EVENT = 'iii:language'

const isLanguage = (value: string | null | undefined): value is Language =>
  LANGUAGES.some((language) => language.value === value)

export function readLanguagePreference(): LanguagePreference {
  try {
    const stored = localStorage.getItem(KEY)
    return stored === 'system' || isLanguage(stored) ? stored : 'en'
  } catch {
    return 'en'
  }
}

/** The first of the browser's languages there is a file for: `de-AT` is `de`. */
export function resolveLanguage(
  preference: LanguagePreference,
  browser: readonly string[] = navigator.languages,
): Language {
  if (preference !== 'system') return preference
  for (const tag of browser) {
    const language = tag.split('-')[0]
    if (isLanguage(language)) return language
  }
  return 'en'
}

/** What the page shows. Not always what was chosen: a file can fail. */
let shown: Language | undefined
let wanted: Language | undefined
let failed = false

async function applyLanguage(): Promise<void> {
  const language = resolveLanguage(readLanguagePreference())
  if (wanted === language) return
  wanted = language
  try {
    await setLocale(language)
    if (wanted !== language) return
    shown = language
    failed = false
  } catch (error) {
    if (wanted !== language) return
    // Offline, or the file went with an update: what shows now stays, and the
    // setting says so.
    console.warn(`[language] could not load ${language}`, error)
    if (!shown) {
      await setLocale('en')
      if (wanted !== language) return
      shown = 'en'
    }
    failed = true
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

export function saveLanguagePreference(next: LanguagePreference): void {
  try {
    localStorage.setItem(KEY, next)
  } catch {
    // Blocked storage: the choice can't be kept, so nothing changes.
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key === null || event.key === KEY) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useLanguagePreference(): LanguagePreference {
  return useSyncExternalStore(subscribe, readLanguagePreference, () => 'en')
}

/**
 * The language of the translated texts on screen, for the `lang` of a part
 * that has them: a screen reader picks its voice by it. `<html>` stays
 * English as long as most of the console is.
 */
export function useShownLanguage(): string {
  return useSyncExternalStore(
    subscribe,
    () => shown ?? SOURCE,
    () => SOURCE,
  )
}

/** Whether the chosen language couldn't be loaded, so another one shows. */
export function useLanguageFailed(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => failed,
    () => false,
  )
}

/** Follows the setting, here and in other tabs, and the browser's languages. */
export function startLanguage(): Promise<void> {
  subscribe(() => void applyLanguage())
  window.addEventListener('languagechange', () => void applyLanguage())
  return applyLanguage()
}
