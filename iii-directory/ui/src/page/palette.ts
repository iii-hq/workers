/**
 * Agents, skills and kits in the command palette, before the page is even
 * open. One combined source answers a query across the three collections
 * — the worker has no unified search function, so this fetches each
 * collection's list and filters client-side, the same as the in-page filter
 * does. Rows open the page on that collection with the entry selected (see
 * the page's panelContext handler), and one command per section opens it
 * by the word people look for: "agents", "skills" or "kits". Registered
 * from setup, so it exists only while the iii-directory worker is
 * connected; older consoles without `host.palette` / `host.commands` simply
 * get nothing.
 */

import type { Host, PaletteSourceRow } from '@iii-dev/console-ui'
import { PAGE_TITLE } from './title'

const ROWS = 30

export type DirectoryCollection = 'skills' | 'agents' | 'kits'

const COLLECTIONS: {
  id: DirectoryCollection
  label: string
  listFn: string
}[] = [
  { id: 'agents', label: 'Agent', listFn: 'directory::agents::list' },
  { id: 'skills', label: 'Skill', listFn: 'directory::skills::list' },
  { id: 'kits', label: 'Kit', listFn: 'directory::kits::list' },
]

interface Row {
  key: string
  title: string
  description: string
}

async function listCollection(host: Host, collection: (typeof COLLECTIONS)[number]): Promise<Row[]> {
  const payload = collection.id === 'skills' ? { include_description: true } : {}
  const out = await host.iii.call<Record<string, unknown>>(collection.listFn, payload)
  // Skills answer `{ skills }`, agent profiles `{ agents }`, kits `{ kits }`.
  const items = (out.skills ?? out.agents ?? out.kits ?? []) as Record<string, unknown>[]
  return items
    .map((item) => ({
      key: String(item.id ?? item.kit ?? item.name ?? ''),
      title: String(item.title || item.name || item.kit || item.id || ''),
      description: String(item.description ?? ''),
    }))
    .filter((row) => row.key !== '')
}

export function registerDirectoryPalette(host: Host): void {
  host.palette?.registerSource({
    id: 'directory-entries',
    title: PAGE_TITLE,
    kind: 'item',
    minQuery: 2,
    // People look an agent or a skill up by its name: these rows answer a
    // plain typed query, beside the pages and commands.
    bare: true,
    async search(query, { signal }) {
      const needle = query.toLowerCase()
      // One collection that cannot answer (kits on an older worker) never
      // hides the others.
      const lists = await Promise.all(
        COLLECTIONS.map((collection) => listCollection(host, collection).catch(() => [] as Row[])),
      )
      if (signal.aborted) return []
      const rows: PaletteSourceRow[] = []
      for (let i = 0; i < COLLECTIONS.length; i++) {
        const collection = COLLECTIONS[i]
        for (const row of lists[i]) {
          if (rows.length >= ROWS) break
          const haystack = `${row.title} ${row.key} ${row.description}`.toLowerCase()
          if (!haystack.includes(needle)) continue
          rows.push({
            id: `${collection.id}:${row.key}`,
            title: row.title || row.key,
            detail: collection.label,
            keywords: [row.key],
            run: () =>
              host.panels?.open({
                pageId: 'directory',
                context:
                  collection.id === 'kits'
                    ? { collection: 'kits', kit: row.key }
                    : { collection: collection.id, key: row.key },
              }),
          })
        }
      }
      return rows
    },
  })

  const open = (context: Record<string, string>) => () => host.panels?.open({ pageId: 'directory', context })
  host.commands?.register('directory', [
    {
      id: 'open',
      title: 'Open Agents',
      detail: 'Agent profiles: instructions, model, skills and functions',
      keywords: ['agents', 'agent profiles', 'profiles', 'directory'],
      run: open({ collection: 'agents' }),
    },
    {
      id: 'open-skills',
      title: 'Open Skills',
      detail: 'The markdown files agents read when a task calls for them',
      keywords: ['skills', 'skill', 'directory'],
      run: open({ collection: 'skills' }),
    },
    {
      id: 'open-kits',
      title: 'Open Kits',
      detail: 'Agents, skills and workers installed together',
      keywords: ['kits', 'kit', 'install', 'directory'],
      run: open({ collection: 'kits' }),
    },
    {
      id: 'new-agent',
      title: 'New agent',
      detail: 'Create an agent profile',
      keywords: ['agent', 'profile', 'create', 'add'],
      run: open({ collection: 'agents', action: 'create' }),
    },
    {
      id: 'new-skill',
      title: 'New skill',
      detail: 'Write a skill',
      keywords: ['skill', 'create', 'add'],
      run: open({ collection: 'skills', action: 'create' }),
    },
    {
      id: 'install-kit',
      title: 'Install kit',
      detail: 'Search the registry or paste a kit reference',
      keywords: ['kits', 'registry', 'directory'],
      run: open({ collection: 'kits', action: 'install' }),
    },
  ])
}
