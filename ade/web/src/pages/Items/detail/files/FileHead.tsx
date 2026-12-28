// From T3 Code (MIT), see ade/NOTICE.
import {
  ChevronDown,
  ChevronRight,
  MessageSquare,
  MessageSquarePlus,
} from '@iii-workers/icons'
import { useId } from 'react'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/shadcn/checkbox'
import { IconButton } from '@/components/ui/IconButton'
import { Hint } from '../../list/hint'
import { SizeStat } from '../../list/presentation'
import { findAction } from '../allowed-actions'
import { type CodeItem, useCode } from './code-context'
import { isLong } from './folds'

export function FoldButton({ item }: { item: CodeItem }) {
  const { fold } = useCode()
  const folded = item.collapsed === true
  return (
    <IconButton
      size="xs"
      label={`${folded ? 'Unfold' : 'Fold'} ${item.id}`}
      tooltip={false}
      aria-expanded={!folded}
      className="mr-1"
      onClick={() => fold(item.id, !folded)}
    >
      {folded ? <ChevronRight /> : <ChevronDown />}
    </IconButton>
  )
}

export function FileMeta({ item }: { item: CodeItem }) {
  const { fold, choose, canComment } = useCode()
  const { file } = item
  const threads = file.open_threads ?? 0
  return (
    <span className="flex items-center gap-2 text-meta text-ink-faint">
      {item.collapsed && threads > 0 ? (
        <Hint
          label={`${threads} open ${threads === 1 ? 'conversation' : 'conversations'}`}
          className="items-center gap-1 tabular-nums"
        >
          <MessageSquare aria-hidden className="size-4" />
          {threads}
        </Hint>
      ) : null}
      {item.collapsed && isLong(file) ? (
        <Button size="xs" variant="link" onClick={() => fold(item.id, false)}>
          Show
        </Button>
      ) : null}
      <SizeStat size={file} />
      {canComment && item.fileDiff.hunks.length > 0 ? (
        <IconButton
          size="xs"
          label="Comment on a line"
          onClick={() => choose(item.id)}
        >
          <MessageSquarePlus />
        </IconButton>
      ) : null}
      <ViewedBox item={item} />
    </span>
  )
}

function ViewedBox({ item: { file, viewed, changed } }: { item: CodeItem }) {
  const { tick } = useCode()
  const reason = useId()
  const action = findAction(file.can, 'view_file')
  if (!action) return null
  const why = action.blocked?.why
  const label = (
    // biome-ignore lint/a11y/noLabelWithoutControl: the checkbox brings its own input
    <label className="flex h-7 shrink-0 cursor-pointer items-center gap-1.5 select-none">
      <Checkbox
        aria-label={
          changed ? `Viewed ${file.path}, changed since` : `Viewed ${file.path}`
        }
        checked={viewed}
        aria-describedby={why ? reason : undefined}
        disabled={!!why}
        onCheckedChange={(next) => tick(file, next)}
      />
      {why ? (
        <span id={reason} className="sr-only">
          {why}
        </span>
      ) : null}
      {changed ? (
        <span className="text-warn">Changed</span>
      ) : (
        <span className="hidden @md:inline">Viewed</span>
      )}
    </label>
  )
  const hint =
    why ?? (changed ? 'It has changed since you marked it as viewed.' : null)
  return hint ? <Hint label={hint}>{label}</Hint> : label
}
