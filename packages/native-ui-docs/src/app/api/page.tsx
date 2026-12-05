import { DocPageView } from '@/components/doc-page'
import { guide } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'

const page = guide('api')

export const metadata = metadataOf(page)

export default function ApiPage() {
  return <DocPageView page={page} />
}
