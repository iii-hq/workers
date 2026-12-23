import { FileText } from '@iii-workers/icons'
import Link from 'next/link'
import type { ReactNode } from 'react'
import { groupOf, sinceOf } from '@/lib/catalog'
import { type DocPage, hrefOf, neighbours, pageBody } from '@/lib/docs'
import { BASE_PATH } from '@/lib/site'
import { CopyButton } from './copy-button'
import { Prose } from './prose'

/**
 * A page of the site: its header (with links to its Markdown), its Markdown drawn as HTML on the server, and
 * prev / next. `children` come after the body (the overview's index, the catalogue, the icon grid).
 */
export function DocPageView({
  page,
  children,
  body,
  wide,
}: {
  page: DocPage
  children?: ReactNode
  body?: string
  /** Wider than the reading column (the catalogue's cards). */
  wide?: boolean
}) {
  const md = `${BASE_PATH}/${page.mdSlug}.md`
  const { prev, next } = neighbours(page)
  const type = page.type
  return (
    <article className={wide ? 'page page-wide' : 'page'}>
      <header className="page-header">
        <div className="page-eyebrow">
          {type ? (
            <>
              <span>{groupOf(type.name).title}</span>
              <span className="pill" title={`Added in catalogue ${sinceOf(type.name)}`}>
                catalogue {sinceOf(type.name)}
              </span>
            </>
          ) : (
            <span>Guide</span>
          )}
        </div>
        <h1 className="page-title">{page.title}</h1>
        {page.description ? <p className="page-description">{page.description}</p> : null}
        <div className="page-actions">
          <a className="chip-link" href={md} type="text/markdown">
            <FileText size={14} aria-hidden />
            Markdown
          </a>
          <CopyButton fetchText={md} label="Copy page" />
        </div>
      </header>
      <Prose markdown={body ?? pageBody(page)} />
      {children}
      <nav className="pager" aria-label="Pages">
        {prev ? (
          <Link className="pager-link" href={hrefOf(prev)} prefetch={false}>
            <span className="pager-label">Previous</span>
            <span className="pager-title">{prev.title}</span>
          </Link>
        ) : null}
        {next ? (
          <Link className="pager-link" href={hrefOf(next)} data-next prefetch={false}>
            <span className="pager-label">Next</span>
            <span className="pager-title">{next.title}</span>
          </Link>
        ) : null}
      </nav>
      <footer className="site-footer">
        This page as <a href={md}>Markdown</a> · <a href={`${BASE_PATH}/llms.txt`}>llms.txt</a> ·{' '}
        <a href={`${BASE_PATH}/catalog.json`}>catalog.json</a>
      </footer>
    </article>
  )
}
