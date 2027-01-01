import { ALL_COMPONENTS } from '@iii-dev/native-ui-web'
import { HOST_CATALOG, HostTree, type NodeView } from '@iii-dev/native-ui-web/host'
import { parseMarkdown } from '@iii-dev/native-ui-web/markdown'
import { describe, expect, it } from 'vitest'
import { llmsFullTxt, llmsTxt } from '@/lib/agents'
import { anchorOf } from '@/lib/anchor'
import { catalog, GROUPS, SINCE, SUMMARY, slugOf, WEB_CATALOG, WEB_MISSING, webDraws } from '@/lib/catalog'
import { COMPONENT_PAGES, NAV_PAGES, PAGES, pageBody, pageByMdSlug, pageBySlug, pageMarkdown } from '@/lib/docs'
import { examples, examplesOf } from '@/lib/examples'
import { SITE_URL } from '@/lib/site'
import { THUMB_CLOCK, thumbOf, thumbTypes } from '@/lib/thumbs'
import { SINCE as SDK_SINCE } from '../../native-ui/src/generated/catalog'

/** Every heading's anchor in a page's Markdown. */
function anchors(md: string): Set<string> {
  const out = new Set<string>()
  for (const line of md.split('\n')) {
    const m = /^#{1,4} (.+)$/.exec(line)
    if (m) out.add(anchorOf(m[1]))
  }
  return out
}

describe('pages', () => {
  it('has a page, a summary and a group for every catalogue type', () => {
    expect(COMPONENT_PAGES).toHaveLength(catalog.types.length)
    for (const t of catalog.types) {
      expect(pageBySlug.get(slugOf(t.name))?.type?.name).toBe(t.name)
      expect(SUMMARY[t.name], t.name).toBeTruthy()
      expect(
        GROUPS.filter((g) => g.types.includes(t.name)),
        t.name,
      ).toHaveLength(1)
    }
    expect(GROUPS.flatMap((g) => g.types).sort()).toEqual(catalog.types.map((t) => t.name).sort())
  })

  it('has unique slugs, and the navigation holds every page once', () => {
    expect(new Set(PAGES.map((p) => p.slug)).size).toBe(PAGES.length)
    expect(new Set(PAGES.map((p) => p.mdSlug)).size).toBe(PAGES.length)
    expect(NAV_PAGES.map((p) => p.slug).sort()).toEqual(PAGES.map((p) => p.slug).sort())
  })

  it('has a live example for every component, and every example belongs to a page', () => {
    for (const t of catalog.types) expect(examplesOf(t.name).length, t.name).toBeGreaterThan(0)
    const shown = new Set(
      PAGES.flatMap((p) => [...pageBody(p).matchAll(/```example\n([\w-]+)\n```/g)].map((m) => m[1] as string)),
    )
    for (const ex of examples) expect(shown.has(ex.id), `${ex.id} is on no page`).toBe(true)
  })
})

describe('catalogue', () => {
  it('says of each piece the version that the SDK says', () => {
    const sdk: Readonly<Record<string, number>> = SDK_SINCE
    const other = Object.entries(SINCE).filter(([key, since]) => sdk[key] !== undefined && sdk[key] !== since)
    expect(other).toEqual([])
  })

  const types = (n: NodeView): string[] => [n.type, ...Object.values(n.slots ?? {}).flatMap((l) => l.flatMap(types))]

  it('has a thumbnail for every catalogue type, and nothing else', () => {
    expect(thumbTypes().sort()).toEqual(catalog.types.map((t) => t.name).sort())
    expect(THUMB_CLOCK).toBeGreaterThan(0)
  })

  it('draws each type in its own thumbnail, as a tree the web host loads with no violation', () => {
    for (const t of catalog.types) {
      const thumb = thumbOf(t.name)
      expect(thumb, t.name).toBeDefined()
      if (!thumb) continue
      // A piece the web port doesn't draw yet (WEB_MISSING) has a static card made of pieces it does draw.
      if (webDraws(t.name)) expect(types(thumb.tree), t.name).toContain(t.name)
      else expect(types(thumb.tree).every(webDraws), t.name).toBe(true)
      expect(thumb.place, t.name).toBe(thumb.tree.type === 'Page' ? 'page' : 'inline')
      const tree = new HostTree()
      expect(tree.load(thumb.tree), t.name).not.toBeNull()
      expect(tree.violations, t.name).toEqual([])
    }
  })

  it('knows what the web host draws, and previews nothing else', () => {
    expect(WEB_CATALOG).toBe(HOST_CATALOG)
    expect(WEB_MISSING).toEqual(
      catalog.types
        .map((t) => t.name)
        .filter((name) => !ALL_COMPONENTS[name])
        .sort(),
    )
    for (const e of examples) {
      // What it imports: chat.tsx has a Message of its own.
      const imports = e.source.match(/import \{([^}]*)\} from '@iii-dev\/native-ui'/)?.[1].split(/[\s,]+/) ?? []
      const undrawn = WEB_MISSING.filter((name) => imports.includes(name))
      if (e.live) expect(undrawn, e.id).toEqual([])
      if (e.component && !webDraws(e.component)) expect(e.live, e.id).toBe(false)
    }
    expect(examples.filter((e) => e.live && e.catalog > 4).map((e) => e.component ?? e.id)).toEqual(
      expect.arrayContaining([
        ...['HtmlView', 'Button', 'Scroll', 'Canvas', 'Compare', 'Blocks', 'Pin', 'api-files'],
        ...['Ring', 'Road', 'Tiles', 'Spine', 'Timeline', 'HeatGrid', 'Chart', 'Meter', 'Lanes'],
      ]),
    )
  })

  it('links every component from the catalogue page', () => {
    const body = pageBody(pageBySlug.get('catalog') as (typeof PAGES)[number])
    for (const t of catalog.types) expect(body, t.name).toContain(`](/${slugOf(t.name)})`)
  })
})

describe('Markdown', () => {
  it('gives a component its props table, events, and the source of its examples', () => {
    const md = pageMarkdown(pageBySlug.get('chart') as (typeof PAGES)[number])
    expect(md).toMatch(/^# Chart\n/)
    expect(md).toContain('| Prop | Type | Default | Description |')
    expect(md).toContain('| `series` |')
    expect(md).toContain('| `onSelect` |')
    expect(md).toContain('```tsx\n')
    expect(md).toContain("from '@iii-dev/native-ui'")
    expect(md).not.toContain('```example')
    expect(md).toContain(`Source: ${SITE_URL}/chart`)
  })

  it('writes every link absolute, and every site link reaches a page (and its heading)', () => {
    for (const page of PAGES) {
      const md = pageMarkdown(page)
      expect(md, page.slug).not.toMatch(/\]\(\/[^)]/)
      // The links of the body as the site draws it.
      for (const m of pageBody(page).matchAll(/\]\((\/[^)\s]*)\)/g)) {
        const [path, hash] = (m[1] as string).slice(1).split('#') as [string, string | undefined]
        if (/\.(md|txt|json)$/.test(path)) {
          const ok =
            path === 'llms.txt' ||
            path === 'llms-full.txt' ||
            path === 'catalog.json' ||
            pageByMdSlug.has(path.replace(/\.md$/, ''))
          expect(ok, `${page.slug}: ${m[1]}`).toBe(true)
          continue
        }
        const target = pageBySlug.get(path)
        expect(target, `${page.slug}: ${m[1]}`).toBeDefined()
        if (hash && target) expect(anchors(pageBody(target)).has(hash), `${page.slug}: ${m[1]}`).toBe(true)
      }
    }
  })

  it('parses every page with the host parser', () => {
    for (const page of PAGES) expect(parseMarkdown(pageBody(page)).length, page.slug).toBeGreaterThan(0)
  })
})

describe('llms.txt', () => {
  it('lists every page by its Markdown', () => {
    const txt = llmsTxt()
    expect(txt.startsWith('# ')).toBe(true)
    for (const p of PAGES) expect(txt).toContain(`(${SITE_URL}/${p.mdSlug}.md)`)
    expect(txt).toContain(`${SITE_URL}/llms-full.txt`)
    expect(txt).toContain(`${SITE_URL}/catalog.json`)
  })

  it('puts every page in llms-full.txt', () => {
    const full = llmsFullTxt()
    for (const p of PAGES) expect(full).toContain(`Source: ${p.slug ? `${SITE_URL}/${p.slug}` : SITE_URL}\n`)
  })
})
