import { notFound } from 'next/navigation'
import { DocPageView } from '@/components/doc-page'
import { COMPONENT_PAGES, pageBySlug } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'

export const dynamicParams = false

export function generateStaticParams() {
  return COMPONENT_PAGES.map((p) => ({ slug: p.slug }))
}

function pageOf(slug: string) {
  const page = pageBySlug.get(slug)
  return page?.kind === 'component' ? page : undefined
}

export async function generateMetadata({ params }: { params: Promise<{ slug: string }> }) {
  const page = pageOf((await params).slug)
  return page ? metadataOf(page) : {}
}

export default async function ComponentPage({ params }: { params: Promise<{ slug: string }> }) {
  const page = pageOf((await params).slug)
  if (!page) notFound()
  return <DocPageView page={page} />
}
