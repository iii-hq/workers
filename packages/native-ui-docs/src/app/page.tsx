import Link from 'next/link'
import { DocPageView } from '@/components/doc-page'
import { GROUPS, SUMMARY, sinceOf, slugOf } from '@/lib/catalog'
import { guide } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'

const page = guide('overview')

export const metadata = metadataOf(page)

export default function Overview() {
  return (
    <DocPageView page={page}>
      <section aria-labelledby="components" className="prose overview-index">
        <h2 id="components">
          Components
          <a className="anchor" href="#components" aria-label="Link to this section" tabIndex={-1}>
            #
          </a>
        </h2>
        {GROUPS.map((g) => (
          <div key={g.id}>
            <h3 className="group-title">{g.title}</h3>
            <ul className="component-grid">
              {g.types.map((t) => (
                <li key={t}>
                  <Link href={`/${slugOf(t)}`} className="component-card" prefetch={false}>
                    <span className="component-card-name">
                      {t}
                      {sinceOf(t) > 1 ? <span className="pill">v{sinceOf(t)}</span> : null}
                    </span>
                    <span className="component-card-summary">{SUMMARY[t]}</span>
                  </Link>
                </li>
              ))}
            </ul>
          </div>
        ))}
      </section>
    </DocPageView>
  )
}
