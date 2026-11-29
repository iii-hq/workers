/** What the site serves to agents: llms.txt (the index) and llms-full.txt (every page in one file). */

import { GROUPS } from './catalog'
import { COMPONENT_PAGES, type DocPage, NAV_PAGES, pageMarkdown } from './docs'
import { SITE_DESCRIPTION, SITE_NAME, SITE_URL } from './site'

const mdUrl = (p: DocPage) => `${SITE_URL}/${p.mdSlug}.md`

/** The llms.txt index (llmstxt.org): the guides, then the components by group, each with its Markdown. */
export function llmsTxt(): string {
  const guides = NAV_PAGES.filter((p) => p.kind !== 'component')
  const lines = [
    `# ${SITE_NAME}`,
    '',
    `> ${SITE_DESCRIPTION}`,
    '',
    'Every page is also Markdown at its address plus `.md`. The canonical schema of the catalogue (types, props, enums, events, slots, requests, limits) is the JSON below.',
    '',
    '## Guides',
    '',
    ...guides.map((p) => `- [${p.title}](${mdUrl(p)}): ${p.description}`),
    '',
  ]
  for (const g of GROUPS) {
    lines.push(`## Components: ${g.title}`, '')
    for (const t of g.types) {
      const p = COMPONENT_PAGES.find((c) => c.title === t)
      if (p) lines.push(`- [${p.title}](${mdUrl(p)}): ${p.description}`)
    }
    lines.push('')
  }
  lines.push(
    '## Optional',
    '',
    `- [llms-full.txt](${SITE_URL}/llms-full.txt): every page above in one file`,
    `- [catalog.json](${SITE_URL}/catalog.json): the catalogue as JSON`,
    '',
  )
  return lines.join('\n')
}

/** Every page's Markdown, in the navigation's order, separated by rules. */
export function llmsFullTxt(): string {
  return `${NAV_PAGES.map(pageMarkdown).join('\n---\n\n')}`
}
