import { harnessLogo } from '@/lib/harness-marks'
import { III_MARK_DOTS, III_MARK_STEMS, III_MARK_VIEWBOX } from '@/lib/iii-mark'
import { cn } from '@/lib/utils'
import { ProviderIcon } from './ProviderIcon'

/** iii's mark, in the text colour: the brand geometry (`lib/iii-mark`). */
function IiiMark({ className }: { className?: string }) {
  return (
    <svg
      viewBox={III_MARK_VIEWBOX}
      aria-hidden="true"
      data-harness-mark="iii"
      className={cn('size-4 shrink-0 fill-current', className)}
    >
      {[...III_MARK_DOTS, ...III_MARK_STEMS].map((rect) => (
        <rect key={`${rect.x},${rect.y}`} {...rect} />
      ))}
    </svg>
  )
}

/**
 * A harness's mark at the shared 16px icon size (chat harnesses D7): in the
 * composer's Harness chip, the chat list, the header and Settings.
 */
export function HarnessMark({
  harnessId,
  name,
  className,
}: {
  harnessId: string
  /** The harness's name, for the initial-letter fallback. */
  name?: string
  className?: string
}) {
  if (harnessId === 'iii') return <IiiMark className={className} />
  const logo = harnessLogo(harnessId)
  // A colour logo is drawn as its maker drew it; a mask would flatten it
  // to one colour (and a mark on its own tile to a square).
  if (logo?.colour) {
    return (
      <img
        alt=""
        aria-hidden
        data-harness-mark={harnessId}
        src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(logo.svg)}`}
        className={cn('size-4 shrink-0', className)}
        draggable={false}
      />
    )
  }
  return (
    <ProviderIcon
      iconSvg={logo?.svg}
      label={name || harnessId}
      className={className}
    />
  )
}
