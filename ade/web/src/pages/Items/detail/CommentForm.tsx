// From T3 Code (MIT), see ade/NOTICE.
import { type RefObject, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Textarea } from '@/components/shadcn/textarea'
import { ActionField } from './ActionField'
import { findAction } from './allowed-actions'
import { COMMENT, clearDraft, useDraft } from './drafts'
import { textField } from './files/actions'
import { readDrafts } from './files/review-drafts'
import { type Extra, useItemActions } from './item-actions'
import { NOTE } from './said-since'
import { forComment } from './writing/material'
import { readAnswer, WritingHelp } from './writing/WritingHelp'

/** Says something, or closes and reopens with a word on it. */
export function CommentForm({
  textarea,
  onSent,
}: {
  textarea?: RefObject<HTMLTextAreaElement | null>
  onSent?: () => void
}) {
  const { answer, drafts, busy, run, ask } = useItemActions()
  const [text, setText] = useDraft(drafts, COMMENT)
  const [values, setValues] = useState<Extra>({})
  const comment = findAction(answer.can, 'comment')
  if (!comment) return null
  const why = comment.blocked?.why
  const field = textField(comment)
  // Such as whether customers can read it.
  const others = (comment.needs ?? []).filter(
    (need) =>
      need.field !== field && need.of !== 'line' && need.of !== 'line_comments',
  )
  const turn = (['close', 'reopen'] as const)
    .map((name) => findAction(answer.can, name))
    .find((action) => action?.needs?.some((need) => need.field === NOTE))
  const ready =
    !!text.trim() &&
    !busy &&
    !why &&
    others.every((need) => !need.required || !!values[need.field])

  /** Not sent or changed in another window since. */
  const isStill = () => readDrafts(drafts).answers[COMMENT] === text
  const sent = () => {
    clearDraft(drafts, COMMENT, text)
    onSent?.()
  }
  const send = async () => {
    if (!ready) return
    const extra = { ...values, [field]: text.trim() }
    await run(comment, () => (isStill() ? extra : null), undefined, sent)
  }
  return (
    <form
      className="space-y-2"
      onSubmit={(event) => {
        event.preventDefault()
        void send()
      }}
    >
      <Textarea
        ref={textarea}
        dir="auto"
        aria-label="Comment"
        placeholder={why ?? 'Leave a comment'}
        className="max-h-64"
        disabled={!!busy || !!why}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey)) return
          event.preventDefault()
          if (!event.repeat) void send()
        }}
      />
      {why ? null : (
        <WritingHelp
          kind="comment"
          name={COMMENT}
          value={text}
          read={readAnswer(drafts, COMMENT)}
          locked={!!busy}
          material={(own) => forComment(answer, own)}
          onChange={setText}
        />
      )}
      {others.map((need) => (
        <ActionField
          key={need.field}
          need={need}
          names={comment.choices ?? undefined}
          value={values[need.field]}
          onChange={(value) => setValues({ ...values, [need.field]: value })}
        />
      ))}
      <div className="flex flex-wrap justify-end gap-2">
        {turn && !turn.blocked ? (
          <Button
            size="sm"
            variant={turn.action === 'close' ? 'destructive' : 'secondary'}
            disabled={!text.trim() || !!busy}
            onClick={() =>
              ask({
                action: turn,
                filled: { [NOTE]: text.trim() },
                still: () => (isStill() ? {} : null),
                onDone: sent,
              })
            }
          >
            {turn.action === 'close' ? 'Close' : 'Reopen'} with comment…
          </Button>
        ) : null}
        <Button type="submit" size="sm" disabled={!ready}>
          {busy ? 'Working…' : 'Comment'}
        </Button>
      </div>
    </form>
  )
}
