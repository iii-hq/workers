// From T3 Code (MIT), see ade/NOTICE.
import { ChevronDown, ChevronRight, MessageSquare } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { Hint } from '../../list/hint'
import { SizeStat } from '../../list/presentation'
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
  const { fold } = useCode()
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
    </span>
  )
}
