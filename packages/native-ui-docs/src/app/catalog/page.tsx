import { CatalogBrowser } from '@/components/catalog-browser'
import { DocPageView } from '@/components/doc-page'
import { keywordsOf, SpecCard } from '@/components/spec-card'
import { catalog, GROUPS, type TypeSpec } from '@/lib/catalog'
import { catalogIntro, guide } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'

const page = guide('catalog')

export const metadata = metadataOf(page)

const typeByName = new Map(catalog.types.map((t) => [t.name, t]))

/** Every component as a card (its picture, tag, catalogue, main props and events), by group, with a search. */
export default function Catalogue() {
  const groups = GROUPS.map((g) => ({
    id: g.id,
    title: g.title,
    items: g.types.map((name) => {
      const type = typeByName.get(name) as TypeSpec
      return { name, keywords: keywordsOf(type, g.title), card: <SpecCard type={type} /> }
    }),
  }))
  return (
    <DocPageView page={page} body={catalogIntro()} wide>
      <CatalogBrowser groups={groups} />
    </DocPageView>
  )
}
