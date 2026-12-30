import { ArrowLeft, ArrowRight } from '@iii-workers/icons'
import type { Metadata } from 'next'
import { notFound } from 'next/navigation'
import { CodeBlock } from '@/components/code-block'
import { Figure } from '@/components/figure'
import { SiteLink } from '@/components/site-link'
import { WindowStage } from '@/components/window-stage'
import { bundleOf, DASHBOARDS, dashboardOf, exampleOf } from '@/lib/dashboards'
import { pageBySlug } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'

type Props = { params: Promise<{ id: string }> }

export const dynamicParams = false
export const generateStaticParams = () => DASHBOARDS.map((d) => ({ id: d.id }))

export async function generateMetadata({ params }: Props): Promise<Metadata> {
  const page = pageBySlug.get(`dashboards/${(await params).id}`)
  return page ? metadataOf(page) : {}
}

/** One dashboard: running in a window of any width, on its colour, and its source under it. */
export default async function DashboardPage({ params }: Props) {
  const d = dashboardOf((await params).id)
  const source = d && exampleOf(d)?.source
  if (!d || !source) notFound()
  const at = DASHBOARDS.indexOf(d)
  const prev = DASHBOARDS[(at - 1 + DASHBOARDS.length) % DASHBOARDS.length]
  const next = DASHBOARDS[(at + 1) % DASHBOARDS.length]
  const Icon = d.icon
  return (
    <>
      <section className={`dash-hero h-${d.hue}`} aria-labelledby="title">
        <header>
          <SiteLink className="dash-back" href="/dashboards">
            <ArrowLeft size={18} aria-hidden />
            Dashboards
          </SiteLink>
          <h1 className="pixel" id="title">
            {d.name}
          </h1>
          <p>
            {d.line} <b>{d.look}</b>
          </p>
          <Icon className="dash-hero-icon" size={64} aria-hidden />
        </header>
        <WindowStage bundle={bundleOf(d)} start={d.wide ? 'computer' : 'phone'} height={720} />
      </section>
      <section className="sec sec-tight" aria-labelledby="source">
        <h2 className="pixel sec-title" id="source">
          Take it
        </h2>
        <p className="sec-lead">This is all of it, in one file. Change the numbers for yours.</p>
        <CodeBlock code={source} language="tsx" title={`examples/dash-${d.id}.tsx`} className="dash-source" />
      </section>
      <nav className="dash-next" aria-label="Other dashboards">
        {prev ? (
          <SiteLink className={`h-${prev.hue}`} href={`/dashboards/${prev.id}`}>
            <ArrowLeft size={24} aria-hidden />
            <b>{prev.name}</b>
            <span>{prev.line}</span>
            <Figure className="dash-next-fig" />
          </SiteLink>
        ) : null}
        {next ? (
          <SiteLink className={`h-${next.hue}`} href={`/dashboards/${next.id}`}>
            <ArrowRight size={24} aria-hidden />
            <b>{next.name}</b>
            <span>{next.line}</span>
            <Figure className="dash-next-fig" delay={0.7} />
          </SiteLink>
        ) : null}
      </nav>
    </>
  )
}
