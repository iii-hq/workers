import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { vi } from 'vitest'

/**
 * Stands in for the console's server: a language's file comes from the disk,
 * anything else fails. Returns the addresses that were asked for.
 */
export function serveLanguageFiles(): string[] {
  const asked: string[] = []
  vi.stubGlobal('fetch', async (input: string | URL | Request) => {
    const url = input instanceof Request ? input.url : String(input)
    asked.push(url)
    const file = /\/translations\/([a-z]+\.json)$/.exec(url.split('?')[0])?.[1]
    if (!file) throw new Error(`no network in tests: ${url}`)
    const path = join(import.meta.dirname, '../i18n/translations', file)
    return new Response(await readFile(path, 'utf8'))
  })
  return asked
}
