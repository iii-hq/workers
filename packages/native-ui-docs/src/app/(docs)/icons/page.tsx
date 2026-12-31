import { DocPageView } from '@/components/doc-page'
import { IconGrid } from '@/components/icon-grid'
import { catalog } from '@/lib/catalog'
import { guide, iconsIntro } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'

const page = guide('icons')

export const metadata = metadataOf(page)

export default function IconsPage() {
  return (
    <DocPageView page={page} body={iconsIntro()}>
      <div style={{ marginTop: 28 }}>
        <IconGrid names={catalog.icons.names} />
      </div>
    </DocPageView>
  )
}
