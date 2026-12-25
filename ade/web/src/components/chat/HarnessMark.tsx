import { BrandLogo } from '@/components/ui/BrandLogo'
import type { HarnessEntry } from '@/lib/harnesses'
import { harnessLogo } from '@/lib/logos'

/**
 * What runs a chat: the harness's logo, in the model picker and its
 * trigger, the
 * chat's header, the sidebar's harness sections and Settings (chat harnesses
 * D7). A model's logo never stands for the chat (`ModelMark`).
 */
export function HarnessMark({
  harness,
  className,
}: {
  /** The harness's whole catalogue row (`harnessEntry`): an agent this
   *  console doesn't know brings its own logo in it. */
  harness: Pick<HarnessEntry, 'id' | 'name' | 'mark' | 'icon_svg'>
  className?: string
}) {
  return (
    <BrandLogo
      found={harnessLogo(harness)}
      label={harness.name || harness.id}
      className={className}
    />
  )
}
