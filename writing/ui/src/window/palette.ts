import type { Host, PaletteSourceRow } from '@iii-dev/console-ui'
import type { Kind } from '../live'
import { choices } from './kinds'
import { openWindow } from './open'

/** Other words people type for these. */
const ALSO: Record<string, string[]> = {
  email: ['mail', 'gmail', 'outlook', 'reply'],
  message: ['slack', 'teams', 'chat', 'reply'],
  invitation: ['calendar', 'meeting', 'event', 'invite'],
  ticket: ['jira', 'linear', 'issue', 'bug'],
  'release-notes': ['changelog', 'version'],
}

/** "Write a text", and a row for each kind the query fits. */
export function rowsFor(query: string, kinds: readonly Kind[]): PaletteSourceRow[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  const { everyday, more } = choices(kinds)
  const rows = [
    { id: 'write', title: 'Write a text', keywords: ['draft', 'generate', 'writing'], run: () => openWindow(null) },
    ...[...everyday, ...more].map(({ id, label }) => ({
      id: `write-${id}`,
      title: `Write: ${label}`,
      keywords: [id, ...(ALSO[id] ?? [])],
      run: () => openWindow(id),
    })),
  ]
  const fits = (row: (typeof rows)[number]) => {
    const text = [row.title, ...row.keywords].join(' ').toLowerCase()
    return words.every((word) => text.includes(word))
  }
  return rows.filter(fits)
}

/** The palette asks on every key, and the list comes from all functions of the engine. */
const FRESH_MS = 60_000

export function registerPalette(host: Host) {
  let last: { at: number; kinds: Promise<Kind[]> } | null = null
  const kindsNow = () => {
    if (last && Date.now() - last.at < FRESH_MS) return last.kinds
    const kinds = host.iii
      .call<{ kinds: Kind[] }>('writing::kinds', {}, { timeoutMs: 5_000 })
      .then((answer) => answer.kinds)
    last = { at: Date.now(), kinds }
    // A failed one is not kept.
    kinds.catch(() => {
      if (last?.kinds === kinds) last = null
    })
    return kinds
  }
  host.palette?.registerSource({
    id: 'write',
    title: 'Writing',
    kind: 'item',
    minQuery: 2,
    bare: true,
    async search(query, { signal }) {
      const kinds = await kindsNow()
      return signal.aborted ? [] : rowsFor(query, kinds)
    },
  })
}
