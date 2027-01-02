// From T3 Code (MIT), see ade/NOTICE.
import {
  Check,
  Copy,
  Ellipsis,
  ExternalLink,
  GitMerge,
  Link,
  MessageSquare,
  RefreshCw,
  X,
} from '@iii-workers/icons'
import { Fragment } from 'react'
import { Badge } from '@/components/shadcn/badge'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { IconButton } from '@/components/ui/IconButton'
import { copyTextToClipboard } from '@/lib/clipboard'
import { autoMergeWaits, QUEUE_WAITS } from '@/lib/merge-button'
import { cn } from '@/lib/utils'
import { Hint } from '../list/hint'
import { stateLook } from '../list/presentation'
import type { ItemAction } from '../types'
import {
  findAction,
  isQueued,
  menuGroups,
  opensDialog,
  primaryOf,
  waitLabel,
  wordsOf,
} from './allowed-actions'
import { ChatActions } from './chat/ChatActions'
import { REVIEW, useDraft } from './drafts'
import { useDrafts } from './files/review-drafts'
import { useItemActions } from './item-actions'
import { MainMergeButton, MergeMenu, type Method } from './merging'
import { ServiceLink, webUrl } from './ServiceLink'

/** Also beside a conflict or a draft: once that is gone, it goes in. */
function WaitsBadge() {
  const { answer } = useItemActions()
  const { category } = answer.item.state
  const label = waitLabel(answer)
  if (!label || (category !== 'open' && category !== 'draft')) return null
  return (
    <Hint
      label={
        isQueued(answer) ? QUEUE_WAITS : autoMergeWaits(answer.item.provider)
      }
    >
      <Badge variant="secondary">
        <GitMerge aria-hidden />
        {label}
      </Badge>
    </Hint>
  )
}

function PrimaryAction({ method }: { method: Method }) {
  const { answer, service, busy, start } = useItemActions()
  const primary = primaryOf(answer)
  if (!primary) return null
  if (primary.kind === 'state') {
    const { Icon, label, tone } = stateLook(answer.item)
    return (
      <Badge variant="outline">
        <span className={cn('inline-flex items-center gap-1', tone)}>
          <Icon aria-hidden className="size-4" />
          {label}
        </span>
      </Badge>
    )
  }
  // Said beside it (`WaitsBadge`).
  if (primary.kind === 'waits') return null
  if (primary.kind === 'conflicts')
    return (
      <ServiceLink
        size="xs"
        variant="secondary"
        aria-label={`Resolve conflicts on ${service}`}
      >
        Resolve conflicts
        <span className="@max-md/item:hidden"> on {service}</span>
        <ExternalLink aria-hidden />
      </ServiceLink>
    )
  if (primary.kind === 'merge')
    return (
      <MainMergeButton
        does={primary.does}
        action={primary.action}
        method={method}
      />
    )
  const { action } = primary
  const why = action.blocked?.why
  const button = (
    <Button
      size="xs"
      variant={why ? 'secondary' : 'default'}
      aria-disabled={why ? true : undefined}
      aria-description={why}
      disabled={!!busy}
      onClick={why ? undefined : () => start(action)}
    >
      <span className={why ? 'opacity-50' : undefined}>
        {busy === action ? 'Working…' : wordsOf(action).label}
      </span>
    </Button>
  )
  return why ? <Hint label={why}>{button}</Hint> : button
}

/** Approving, or the way back to a review that was begun. */
function ApproveAction({ onFinishReview }: { onFinishReview: () => void }) {
  const { answer, drafts, busy, ask } = useItemActions()
  const [summary] = useDraft(drafts, REVIEW)
  const { comments } = useDrafts(drafts)
  const approve = findAction(answer.can, 'approve')
  const { category } = answer.item.state
  if (category !== 'open' && category !== 'draft') return null
  if (
    (summary.trim() || comments.length > 0) &&
    (approve || findAction(answer.can, 'review'))
  )
    return (
      <Button size="xs" variant="secondary" onClick={onFinishReview}>
        <MessageSquare aria-hidden />
        <span className="@max-md/item:sr-only">Finish review</span>
      </Button>
    )
  if (findAction(answer.can, 'unapprove'))
    return (
      <Badge variant="outline">
        <Check aria-hidden />
        You approved
      </Badge>
    )
  if (!approve) return null
  const why = approve.blocked?.why
  const button = (
    <Button
      size="xs"
      variant="secondary"
      aria-disabled={why ? true : undefined}
      aria-description={why}
      disabled={!!busy}
      onClick={why ? undefined : () => ask({ action: approve, filled: {} })}
    >
      <Check aria-hidden className={why ? 'opacity-50' : undefined} />
      <span className={cn('@max-md/item:sr-only', why && 'opacity-50')}>
        Approve
      </span>
    </Button>
  )
  // On a narrow page only the tick is left of it.
  return <Hint label={why ?? 'Approve'}>{button}</Hint>
}

function MenuAction({ action }: { action: ItemAction }) {
  const { busy, start } = useItemActions()
  const { label, danger } = wordsOf(action)
  const why = action.blocked?.why
  const more = opensDialog(action) && !label.endsWith('…') ? '…' : ''
  return (
    <DropdownMenuItem
      variant={danger ? 'destructive' : 'default'}
      disabled={!!busy || !!why}
      onClick={() => start(action)}
    >
      <span className="flex max-w-64 min-w-0 flex-col">
        <span>
          {label}
          {more}
        </span>
        {why ? <span className="text-xs text-ink-faint">{why}</span> : null}
      </span>
    </DropdownMenuItem>
  )
}

function ActionsMenu({
  method,
  onRefresh,
}: {
  method: Method
  onRefresh: () => void
}) {
  const { answer, service } = useItemActions()
  const { url, label } = answer.item
  const href = webUrl(url)
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <IconButton label="More" size="xs" data-item-more="">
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
        <MergeMenu method={method} />
        {menuGroups(answer).map((group) => (
          <Fragment key={group[0].action}>
            <DropdownMenuSeparator />
            {group.map((action) => (
              <MenuAction
                key={action.action + JSON.stringify(action.input)}
                action={action}
              />
            ))}
          </Fragment>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

/** On the right of the crumbs. */
export function HeaderActions({
  method,
  reading,
  onRefresh,
  onFinishReview,
  onClose,
}: {
  method: Method
  reading: boolean
  onRefresh: () => void
  onFinishReview: () => void
  onClose: () => void
}) {
  const { busy } = useItemActions()
  return (
    <div className="flex shrink-0 items-center gap-1.5">
      <span
        role="status"
        className="flex min-w-0 items-center gap-1.5 text-xs text-ink-faint"
      >
        {busy ? (
          <span className="truncate @max-md/item:sr-only">
            Sending “{wordsOf(busy).label.replace(/…$/, '')}”
          </span>
        ) : null}
        <RefreshCw
          role="img"
          aria-label={busy ? 'On its way' : 'Reading'}
          className={cn(
            'size-4 shrink-0 motion-safe:animate-spin',
            // Its room is kept, but not where the number needs it.
            !reading && !busy && 'invisible @max-md/item:hidden',
          )}
        />
      </span>
      <ApproveAction onFinishReview={onFinishReview} />
      <WaitsBadge />
      <PrimaryAction method={method} />
      <ChatActions />
      <ActionsMenu method={method} onRefresh={onRefresh} />
      <IconButton label="Close" size="xs" onClick={onClose}>
        <X />
      </IconButton>
    </div>
  )
}
