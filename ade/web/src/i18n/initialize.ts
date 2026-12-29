import { initializeGT } from 'gt-react'
import { LANGUAGES, SOURCE } from './language'

/**
 * Where each language's file lies in the console itself. Fetched rather than
 * imported: a fetch can be given up, and one that fails isn't taken for a
 * chunk that went with an update (`lib/reload-on-stale-chunk.ts`).
 */
const files = import.meta.glob<string>(
  ['./translations/*.json', '!./translations/en.json'],
  { query: '?url&no-inline', import: 'default', eager: true },
)

/** Nobody waits longer for a language than for the English page. */
export const MAX_WAIT_MS = 3_000

async function load(url: string): Promise<Record<string, unknown>> {
  const response = await fetch(url, {
    signal: AbortSignal.timeout(MAX_WAIT_MS),
  })
  if (!response.ok) throw new Error(`${url}: ${response.status}`)
  return response.json()
}

// The library can also ask a service of its maker's; without a project, and
// with both addresses off, it never does.
initializeGT({
  defaultLocale: SOURCE,
  locales: LANGUAGES.map((language) => language.value),
  cacheUrl: null,
  runtimeUrl: null,
  loadTranslations: async (locale: string) => {
    const url = files[`./translations/${locale}.json`]
    return url ? load(url) : {}
  },
})
