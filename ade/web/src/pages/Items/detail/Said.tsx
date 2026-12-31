// From T3 Code (MIT), see ade/NOTICE.
import { FileCode, Trash2 } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import { Hint } from '../list/hint'
import { MetaLine, PersonLabel } from '../list/presentation'
import type { OnLines, Talk, TalkReply } from '../types'
import { Ago } from './Ago'
import { findAction } from './allowed-actions'
import { CommentBody } from './CommentBody'
import { EditButton } from './EditButton'
import { readEdit, useEdit } from './edits'
import { textField } from './files/actions'
import { ofEdit } from './files/review-drafts'
import { InternalMark } from './InternalMark'
import { useItemActions } from './item-actions'
import { TextEditor } from './TextEditor'
import { placeOf, verdictOf } from './talk-order'
import { forComment } from './writing/material'
import { WritingHelp } from './writing/WritingHelp'

/** Whose it is, and from when. */
export function SaidHead({
  entry,
  children,
}: {
  entry: Talk | TalkReply
  children?: ReactNode
}) {
  const verdict = 'kind' in entry ? verdictOf(entry) : null
  return (
    <h3 className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-ink-faint">
      <PersonLabel person={entry.who} nameClassName="font-medium text-ink" />
      {verdict ? (
        <span className={cn('font-medium', verdict.tone)}>{verdict.label}</span>
      ) : null}
      <Ago at={entry.at} />
      <InternalMark entry={entry} />
      {children}
    </h3>
  )
}

export function Place({ on }: { on: OnLines }) {
  return (
    <MetaLine className="text-xs text-ink-faint">
      <span className="flex min-w-0 items-center gap-1">
        <FileCode aria-hidden className="size-4 shrink-0" />
        <span dir="ltr" className="min-w-0 truncate font-code">
          {placeOf(on)}
        </span>
      </span>
      {on.outdated ? <span className="shrink-0">Outdated</span> : null}
    </MetaLine>
  )
}

/** Its text, with what its own `can` allows: change it, delete it. */
export function SaidBody({
  entry,
  className,
}: {
  entry: Talk | TalkReply
  className?: string
}) {
  const { answer, busy, drafts, me, save, ask } = useItemActions()
  const { edit: typed, ...typing } = useEdit(drafts, entry.id)
  // Saving a cut text would lose its rest; other markup would open raw.
  const edit =
    entry.body?.markup === 'markdown' && !entry.body.cut
      ? findAction(entry.can, 'edit')
      : undefined
  const remove = findAction(entry.can, 'delete')
  const value = entry.body?.value ?? ''
  if (typed)
    return (
      <div className={className}>
        <TextEditor
          {...typed}
          label="Edit the comment"
          now={entry.body}
          edit={edit}
          help={
            <WritingHelp
              kind="comment"
              name={ofEdit(entry.id)}
              value={typed.text}
              read={readEdit(drafts, entry.id, typed.from)}
              locked={!!busy}
              from={typed.from}
              isRewrite={typed.isRewrite}
              material={(own) => forComment(answer, own, me)}
              onChange={typing.write}
            />
          }
          onChange={typing.write}
          onCancel={typing.cancel}
          onSave={(edit, text) =>
            void save(edit, { [textField(edit)]: text }, entry.id, () =>
              typing.saved(text),
            )
          }
        />
      </div>
    )
  if (!entry.body && !edit && !remove) return null
  return (
    <div className={cn('group flex min-w-0 items-start gap-1', className)}>
      {entry.body ? (
        <CommentBody text={entry.body} className="flex-1" />
      ) : (
        <span className="flex-1" />
      )}
      <EditButton
        action={edit}
        label="Edit the comment"
        onClick={() => typing.begin(value)}
      />
      {remove ? (
        <span className="shrink-0 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100 pointer-coarse:opacity-100 motion-reduce:transition-none">
          <Hint label={remove.blocked?.why ?? 'Delete the comment'}>
            <Button
              size="icon-xs"
              variant="quiet"
              aria-label="Delete the comment"
              aria-disabled={remove.blocked ? true : undefined}
              aria-description={remove.blocked?.why}
              disabled={!!busy}
              onClick={
                remove.blocked
                  ? undefined
                  : () => ask({ action: remove, filled: {}, about: entry.id })
              }
            >
              <Trash2 />
            </Button>
          </Hint>
        </span>
      ) : null}
    </div>
  )
}
