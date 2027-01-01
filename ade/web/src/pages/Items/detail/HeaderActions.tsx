// From T3 Code (MIT), see ade/NOTICE.
import {
  Copy,
  Ellipsis,
  ExternalLink,
  Link,
  RefreshCw,
  X,
} from '@iii-workers/icons'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { IconButton } from '@/components/ui/IconButton'
import { copyTextToClipboard } from '@/lib/clipboard'
import { cn } from '@/lib/utils'
import { useItemActions } from './item-actions'
import { webUrl } from './ServiceLink'

function ActionsMenu({ onRefresh }: { onRefresh: () => void }) {
  const { answer, service } = useItemActions()
  const { url, label } = answer.item
  const href = webUrl(url)
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <IconButton label="More" size="xs">
            <Ellipsis />
          </IconButton>
        }
      />
      <DropdownMenuContent align="end">
        <DropdownMenuItem onClick={onRefresh}>
          <RefreshCw aria-hidden />
          Look again
        </DropdownMenuItem>
        {href ? (
          <DropdownMenuItem
            render={<a href={href} target="_blank" rel="noopener noreferrer" />}
          >
            <ExternalLink aria-hidden />
            Open on {service}
          </DropdownMenuItem>
        ) : null}
        <DropdownMenuItem onClick={() => void copyTextToClipboard(url)}>
          <Link aria-hidden />
          Copy link
        </DropdownMenuItem>
        <DropdownMenuItem onClick={() => void copyTextToClipboard(label)}>
          <Copy aria-hidden />
          Copy {label}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** On the right of the crumbs. */
export function HeaderActions({
  reading,
  onRefresh,
  onClose,
}: {
  reading: boolean
  onRefresh: () => void
  onClose: () => void
}) {
  return (
    <div className="flex shrink-0 items-center gap-1.5">
      <span role="status" className="inline-flex">
        <RefreshCw
          role="img"
          aria-label="Reading"
          className={cn(
            'size-4 shrink-0 text-ink-faint motion-safe:animate-spin',
            // Its room is kept, but not where the number needs it.
            !reading && 'invisible @max-md/item:hidden',
          )}
        />
      </span>
      <ActionsMenu onRefresh={onRefresh} />
      <IconButton label="Close" size="xs" onClick={onClose}>
        <X />
      </IconButton>
    </div>
  )
}
