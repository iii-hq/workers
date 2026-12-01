import { PAGES, pageByMdSlug, pageMarkdown } from '@/lib/docs'

export const dynamic = 'force-static'
export const dynamicParams = false

export function generateStaticParams() {
  return PAGES.map((p) => ({ slug: p.mdSlug }))
}

/** `<slug>.md` (rewritten here by next.config.ts): the page as Markdown. */
export async function GET(_req: Request, { params }: { params: Promise<{ slug: string }> }) {
  const page = pageByMdSlug.get((await params).slug)
  if (!page) return new Response('Not found\n', { status: 404, headers: { 'content-type': 'text/plain' } })
  return new Response(pageMarkdown(page), { headers: { 'content-type': 'text/markdown; charset=utf-8' } })
}
