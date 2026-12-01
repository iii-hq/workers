import { DocPageView } from '@/components/doc-page'
import { guide } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'

const page = guide('examples')

export const metadata = metadataOf(page)

export default function ExamplesPage() {
  return <DocPageView page={page} />
}
