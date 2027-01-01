import Link from 'next/link'
import { DocPageView } from '@/components/doc-page'
import { SpecCard } from '@/components/spec-card'
import { catalog, GROUPS, type TypeSpec } from '@/lib/catalog'
import { guide } from '@/lib/docs'
import { LOOK, OTHER_LOOK } from '@/lib/look'
import { metadataOf } from '@/lib/metadata'

const page = guide('overview')

export const metadata = metadataOf(page)

const typeByName = new Map(catalog.types.map((t) => [t.name, t]))

export default function Overview() {
  return (
    <DocPageView page={page}>
      <section aria-labelledby="components" className="overview-index">
        <div className="prose">
          <h2 id="components">
            Components
            <a className="anchor" href="#components" aria-label="Link to this section" tabIndex={-1}>
              #
            </a>
          </h2>
          <p>
            Each one as the app draws it. The <Link href="/catalog">catalogue</Link> adds their tags, main props and
            events, and a search.
          </p>
        </div>
        {GROUPS.map((g) => (
          <div key={g.id} className={`h-${(LOOK[g.id] ?? OTHER_LOOK).hue}`}>
            <h3 className="group-title">{g.title}</h3>
            <ul className="spec-grid" data-compact>
              {g.types.map((t) => (
                <li key={t}>
                  <SpecCard type={typeByName.get(t) as TypeSpec} compact />
                </li>
              ))}
            </ul>
          </div>
        ))}
      </section>
    </DocPageView>
  )
}
