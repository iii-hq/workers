// From T3 Code (MIT), see ade/NOTICE.
import { ExternalLink } from '@iii-workers/icons'
import { ProviderIcon } from '@/components/chat/ProviderIcon'
import { cn } from '@/lib/utils'
import { Hint } from '../list/hint'
import { stateLook } from '../list/presentation'
import type { Item } from '../types'
import { webUrl } from './ServiceLink'

const ROW =
  'col-start-1 row-start-1 flex min-w-0 items-center gap-1.5 text-xs transition ease-out motion-reduce:transform-none motion-reduce:transition-none'
const SHOWN = 'translate-y-0 opacity-100 delay-50 duration-150'
const AWAY = 'pointer-events-none opacity-0 duration-100'

function NumberLink({ item }: { item: Item }) {
  const href = webUrl(item.url)
  const className = cn(
    'inline-flex shrink-0 items-center gap-0.5 rounded-sm font-medium',
    stateLook(item).tone,
  )
  if (!href) return <span className={className}>{item.label}</span>
  return (
    <a
      href={href}
      target="_blank"
      rel="noopener noreferrer"
      aria-label={`Open ${item.label} on its service`}
      className={cn(
        className,
        'outline-none underline-offset-2 hover:underline focus-visible:ring-3 focus-visible:ring-ring/50',
      )}
    >
      {item.label}
      <ExternalLink aria-hidden className="size-4" />
    </a>
  )
}

/**
 * The repository and number above the title, swapped for the number and the
 * title once that has scrolled away.
 */
export function Crumbs({
  item,
  condensed,
}: {
  item: Item
  condensed: boolean
}) {
  return (
    <div className="grid h-7 min-w-0 flex-1 items-center overflow-hidden">
      <div
        inert={condensed}
        className={cn(ROW, condensed ? cn(AWAY, '-translate-y-1') : SHOWN)}
      >
        <ProviderIcon
          providerId={item.provider}
          label={item.provider}
          className="size-4"
        />
        <Hint label={`${item.host}/${item.scope}`} className="min-w-0">
          <span className="truncate font-medium text-ink-faint">
            {item.scope}
          </span>
        </Hint>
        <NumberLink item={item} />
      </div>
      <div
        inert={!condensed}
        className={cn(ROW, condensed ? SHOWN : cn(AWAY, 'translate-y-1'))}
      >
        <NumberLink item={item} />
        <span dir="auto" className="min-w-0 truncate font-medium text-ink">
          {item.title}
        </span>
      </div>
    </div>
  )
}
