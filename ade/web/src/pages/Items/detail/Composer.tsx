// From T3 Code (MIT), see ade/NOTICE.
import { MessageSquare, X } from '@iii-workers/icons'
import { useRef } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { IconButton } from '@/components/ui/IconButton'
import { SegmentedControl } from '@/components/ui/ModeToggle'
import { findAction } from './allowed-actions'
import { CommentForm } from './CommentForm'
import { REVIEW, useDraft } from './drafts'
import { useDrafts } from './files/review-drafts'
import { useItemActions } from './item-actions'
import { ReviewForm } from './ReviewForm'
import { verdictsOf } from './review-steps'

export type ComposerMode = 'comment' | 'review'

/** The floating button for a comment or a review. What is begun stays. */
export function Composer({
  mode: wanted,
  onChange,
}: {
  /** `null`: closed. */
  mode: ComposerMode | null
  onChange: (mode: ComposerMode | null) => void
}) {
  const { answer, drafts, busy } = useItemActions()
  const textarea = useRef<HTMLTextAreaElement>(null)
  const { comments } = useDrafts(drafts)
  const [summary] = useDraft(drafts, REVIEW)
  const canComment = !!findAction(answer.can, 'comment')
  const canReview = verdictsOf(answer.can).length > 0
  if (!canComment && !canReview) return null
  const begun = comments.length > 0 || summary.trim() !== ''
  const mode = !canComment ? 'review' : !canReview ? 'comment' : wanted
  const reviewName =
    comments.length > 0 ? `Review (${comments.length})` : 'Review'
  return (
    <Popover
      open={wanted !== null}
      onOpenChange={(open) => {
        if (open) onChange(begun && canReview ? 'review' : 'comment')
        else if (!busy) onChange(null)
      }}
    >
      <PopoverTrigger
        render={
          <Button
            size="icon-lg"
            variant="secondary"
            aria-label={
              comments.length > 0
                ? `Comment or review, ${comments.length} on lines not sent`
                : 'Comment or review'
            }
            className="absolute right-4 bottom-4 z-20"
          />
        }
      >
        <MessageSquare />
        {comments.length > 0 ? (
          <span
            aria-hidden
            className="absolute -top-1 -right-1 flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-meta text-primary-foreground tabular-nums"
          >
            {comments.length}
          </span>
        ) : null}
      </PopoverTrigger>
      <PopoverContent
        side="top"
        align="end"
        sideOffset={8}
        initialFocus={textarea}
        aria-label="Comment or review"
        className="w-96 max-w-[90vw]"
      >
        <div className="flex items-center justify-between gap-2">
          {canComment && canReview ? (
            <SegmentedControl
              aria-label="What to write"
              variant="radio"
              value={mode ?? 'comment'}
              onChange={onChange}
              options={[
                { value: 'comment', label: 'Comment' },
                { value: 'review', label: reviewName },
              ]}
            />
          ) : (
            <span className="text-sm font-medium">
              {mode === 'review' ? reviewName : 'Comment'}
            </span>
          )}
          <IconButton label="Close" size="xs" onClick={() => onChange(null)}>
            <X />
          </IconButton>
        </div>
        {mode === 'review' ? (
          <ReviewForm textarea={textarea} onSent={() => onChange(null)} />
        ) : (
          <CommentForm textarea={textarea} onSent={() => onChange(null)} />
        )}
      </PopoverContent>
    </Popover>
  )
}
