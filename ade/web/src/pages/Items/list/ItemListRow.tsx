// From T3 Code (MIT), see ade/NOTICE.
import { Layers, MessageSquare, Search } from '@iii-workers/icons'
import { memo, type ReactNode } from 'react'
import { ProviderIcon } from '@/components/chat/ProviderIcon'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import type { ItemLabel, ItemRow } from '../types'
import { Hint } from './hint'
import {
  ConflictDot,
  LabelChip,
  PersonAvatar,
  PersonLabel,
  PrivateMark,
  SizeStat,
  StateGlyph,
} from './presentation'
import { type RowStatus, rowStatus } from './row-status'

/** A wider row has room for more of them; the last one shown counts the rest. */
const LABEL_SLOTS = [
  { chip: '', rest: '@xl/item-meta:hidden' },
  { chip: 'hidden @xl/item-meta:inline-flex', rest: '@3xl/item-meta:hidden' },
  { chip: 'hidden @3xl/item-meta:inline-flex', rest: '' },
]

function RowLabels({ labels }: { labels: ItemLabel[] }) {
  return (
    <span className="flex min-w-0 items-center gap-1">
      {labels.slice(0, LABEL_SLOTS.length).map((label, index) => {
        const { chip, rest } = LABEL_SLOTS[index]
        const more = labels.length - index - 1
        return (
          <LabelChip key={label.name} label={label} className={chip}>
            {more > 0 ? (
              <span className={cn('shrink-0', rest)}>+{more}</span>
            ) : null}
          </LabelChip>
        )
      })}
    </span>
  )
}

function StatusWord({ status }: { status: RowStatus }) {
  const { label, tone, Icon, more } = status
  const word = (
    <>
      <Icon aria-hidden className={cn('size-4 shrink-0', tone)} />
      <span className="truncate">{label}</span>
    </>
  )
  const className = 'min-w-0 items-center gap-1'
  return more ? (
    <Hint label={more} className={className}>
      {word}
    </Hint>
  ) : (
    <span className={cn('inline-flex', className)}>{word}</span>
  )
}

/** Its place in the stack: `2/4`. */
function StackMark({ stack }: { stack: NonNullable<ItemRow['stack']> }) {
  const { position, size } = stack
  return (
    <Hint
      label={
        position
          ? `Number ${position} of ${size} on top of each other`
          : `One of ${size} on top of each other`
      }
      className="shrink-0 items-center gap-0.5 tabular-nums"
    >
      <Layers aria-hidden className="size-4" />
      {position ? `${position}/${size}` : size}
    </Hint>
  )
}

function IssueSignals({ row }: { row: ItemRow }) {
  const { assignees, comments } = row
  return (
    <>
      {assignees?.length ? (
        <Hint
          label={`Assigned to ${assignees.map(({ name }) => name).join(', ')}`}
          className="items-center -space-x-1"
        >
          {assignees.slice(0, 3).map((person) => (
            <span
              key={person.id}
              className="inline-flex rounded-full ring-1 ring-background"
            >
              <PersonAvatar person={person} />
            </span>
          ))}
        </Hint>
      ) : null}
      {comments ? (
        <span className="inline-flex items-center gap-0.5 tabular-nums">
          <MessageSquare aria-hidden className="size-4" />
          <span className="sr-only">Comments: </span>
          {comments}
        </span>
      ) : null}
    </>
  )
}

export interface ItemListRowProps {
  row: ItemRow
  /** In words, so that only the rows whose age changed are drawn again. */
  age: string
  selected: boolean
  /** Only when the list has several services or hosts. */
  service?: string
  /** The list can have more than one repository or project. */
  showScope: boolean
  foundElsewhere: boolean
  onSelect: (row: ItemRow) => void
}

/** Title first; a narrow list gives it a line or two of its own. */
export const ItemListRow = memo(function ItemListRow({
  row,
  age,
  selected,
  service,
  showScope,
  foundElsewhere,
  onSelect,
}: ItemListRowProps) {
  const isIssue = row.kind === 'issue'
  const status = isIssue ? null : rowStatus(row)
  const signals: ReactNode = isIssue ? (
    <IssueSignals row={row} />
  ) : (
    <>
      {row.stack ? <StackMark stack={row.stack} /> : null}
      {row.size ? <SizeStat size={row.size} /> : null}
    </>
  )
  return (
    <Pressable
      aria-current={selected ? 'true' : undefined}
      data-item-id={row.id}
      onClick={() => onSelect(row)}
      className={cn(
        'item-list-row flex w-full items-center gap-2 rounded-md px-3 py-2.5 text-left',
        selected
          ? 'bg-surface-selected forced-colors:outline-2 forced-colors:-outline-offset-2 forced-colors:outline-solid'
          : 'hover:bg-surface-hover',
      )}
    >
      <span className="relative mt-0.5 inline-flex shrink-0 self-start">
        <StateGlyph item={row} />
        <span className="absolute -right-0.5 -bottom-0.5 inline-flex">
          <ConflictDot item={row} />
        </span>
      </span>
      <span className="min-w-0 flex-1">
        <span className="flex min-w-0 items-center gap-1.5 @max-md/item-list:flex-wrap @max-md/item-list:gap-y-1">
          <span
            dir="auto"
            className="min-w-0 truncate text-sm @max-md/item-list:line-clamp-2 @max-md/item-list:w-full @max-md/item-list:whitespace-normal @max-md/item-list:wrap-anywhere"
          >
            {row.title}
          </span>
          <span className="shrink-0 font-mono text-xs text-ink-faint tabular-nums">
            {row.label}
          </span>
          {row.private ? <PrivateMark /> : null}
          <span className="ml-auto flex shrink-0 items-center gap-1.5 text-meta">
            {signals}
          </span>
        </span>
        <span
          className={cn(
            '@container/item-meta flex min-w-0 items-center gap-1.5 overflow-hidden text-meta text-ink-faint',
            status && '@max-md/item-list:flex-wrap @max-md/item-list:gap-y-1',
          )}
        >
          {foundElsewhere ? (
            <Hint
              label="Found in the text, not in what the row shows"
              className="shrink-0"
            >
              <Search
                role="img"
                aria-label="Found in the text"
                className="size-4"
              />
            </Hint>
          ) : null}
          {service ? (
            <Hint label={service} className="shrink-0">
              <ProviderIcon
                providerId={row.provider}
                label={service}
                className="size-4"
              />
              <span className="sr-only">{service}</span>
            </Hint>
          ) : null}
          {row.author ? (
            <PersonLabel
              person={row.author}
              className="max-w-40"
              nameClassName="sr-only @xs/item-meta:not-sr-only @xs/item-meta:truncate"
            />
          ) : null}
          {showScope ? (
            <span
              dir="ltr"
              className="min-w-0 max-w-max grow basis-12 truncate"
            >
              {row.scope}
            </span>
          ) : null}
          {row.branch?.head ? (
            <Hint
              label={<bdi dir="ltr">{row.branch.head}</bdi>}
              className="block min-w-0 max-w-max grow basis-12 truncate font-mono"
            >
              <bdi dir="ltr">{row.branch.head}</bdi>
            </Hint>
          ) : null}
          {row.labels?.length ? <RowLabels labels={row.labels} /> : null}
          <span
            className={cn(
              'ml-auto flex shrink-0 items-center gap-2 pl-2',
              status &&
                'min-w-0 @max-md/item-list:ml-0 @max-md/item-list:basis-full @max-md/item-list:justify-between @max-md/item-list:pl-0',
            )}
          >
            {status ? <StatusWord status={status} /> : null}
            <time
              dateTime={row.updated_at}
              className="shrink-0 whitespace-nowrap tabular-nums"
            >
              {age}
            </time>
          </span>
        </span>
      </span>
    </Pressable>
  )
})
