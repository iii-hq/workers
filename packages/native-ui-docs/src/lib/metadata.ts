import type { Metadata } from 'next'
import type { DocPage } from './docs'
import { SITE_NAME, SITE_URL } from './site'

/** A page's metadata: its title and description, its address, and its Markdown as an alternate. */
export function metadataOf(page: DocPage): Metadata {
  const url = page.slug ? `${SITE_URL}/${page.slug}` : SITE_URL
  return {
    title: page.slug ? page.title : { absolute: SITE_NAME },
    description: page.description,
    alternates: { canonical: url, types: { 'text/markdown': `${SITE_URL}/${page.mdSlug}.md` } },
    openGraph: { title: page.slug ? page.title : SITE_NAME, description: page.description, url },
  }
}
