import { DocPageView } from '@/components/doc-page'
import { guide } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'

const page = guide('protocol')

export const metadata = metadataOf(page)

export default function ProtocolPage() {
  return <DocPageView page={page} />
}
