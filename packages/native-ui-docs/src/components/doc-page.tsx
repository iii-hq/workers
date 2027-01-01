import { ArrowLeft, ArrowRight, FileText } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { groupOf, sinceOf } from '@/lib/catalog'
import { type DocPage, hrefOf, neighbours, pageBody } from '@/lib/docs'
import type { Hue } from '@/lib/hues'
import { lookOf } from '@/lib/look'
import { BASE_PATH } from '@/lib/site'
import { CopyButton } from './copy-button'
import { Figure } from './figure'
import { Prose } from './prose'
import { SiteLink } from './site-link'

/** The colour of each page that is not a component's (those have their group's). */
const HUES: Partial<Record<DocPage['kind'], Hue>> = {
  home: 'orange',
  dashboards: 'blue',
  dashboard: 'blue',
  workers: 'pink',
  playground: 'green',
  overview: 'teal',
  catalog: 'purple',
  api: 'cyan',
  examples: 'orange',
  icons: 'pink',
  protocol: 'indigo',
}
const hueOf = (page: DocPage): Hue => (page.type ? lookOf(page.type.name).hue : (HUES[page.kind] ?? 'blue'))

/**
 * A written page: its header on a field of its colour (with links to its Markdown), its Markdown drawn as HTML on
 * the server, and the pages before and after it. `children` come after the body (the overview's index, the catalogue, the icon grid).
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
  const Icon = type ? lookOf(type.name).icon : null
  return (
    <article className={`page h-${hueOf(page)}`} data-wide={wide || undefined}>
      <header className="page-header">
        <div className="page-eyebrow">
          {type ? (
            <>
              <span>{groupOf(type.name).title}</span>
              <span className="page-since">since catalogue {sinceOf(type.name)}</span>
            </>
          ) : (
            <span>Guide</span>
          )}
        </div>
        <h1 className="pixel page-title">{page.title}</h1>
        {page.description ? <p className="page-description">{page.description}</p> : null}
        <div className="page-actions">
          <a className="chip-link" href={md} type="text/markdown">
            <FileText size={14} aria-hidden />
            Markdown
          </a>
          <CopyButton fetchText={md} label="Copy page" />
        </div>
        {Icon ? <Icon className="page-icon" size={56} aria-hidden /> : null}
        <Figure className="page-fig" />
        <Figure className="page-fig page-fig-two" delay={0.8} asleep />
      </header>
      <div className="page-body">
        <Prose markdown={body ?? pageBody(page)} />
        {children}
      </div>
      <nav className="dash-next page-next" aria-label="Pages">
        {prev ? (
          <SiteLink className={`h-${hueOf(prev)}`} href={hrefOf(prev)}>
            <ArrowLeft size={24} aria-hidden />
            <b>{prev.title}</b>
            <span>{prev.description}</span>
            <Figure className="dash-next-fig" />
          </SiteLink>
        ) : null}
        {next ? (
          <SiteLink className={`h-${hueOf(next)}`} href={hrefOf(next)}>
            <ArrowRight size={24} aria-hidden />
            <b>{next.title}</b>
            <span>{next.description}</span>
            <Figure className="dash-next-fig" delay={0.7} />
          </SiteLink>
        ) : null}
      </nav>
      <footer className="site-footer">
        This page as <a href={md}>Markdown</a> · <a href={`${BASE_PATH}/llms.txt`}>llms.txt</a> ·{' '}
        <a href={`${BASE_PATH}/catalog.json`}>catalog.json</a>
      </footer>
    </article>
  )
}
