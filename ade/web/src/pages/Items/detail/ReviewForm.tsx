// From T3 Code (MIT), see ade/NOTICE.
import { type RefObject, useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import { Textarea } from '@/components/shadcn/textarea'
import { findAction } from './allowed-actions'
import { clearDraft, REVIEW, useDraft } from './drafts'
import { takesText } from './files/actions'
import { type DraftComment, readDrafts } from './files/review-drafts'
import { useItemActions } from './item-actions'
import { reviewSteps, verdictsOf } from './review-steps'
import { useSendReview } from './use-send-review'
import { forReview } from './writing/material'
import { readAnswer, WritingHelp } from './writing/WritingHelp'

/** A review of the commit on the screen, with the comments on its lines. */
export function ReviewForm({
  textarea,
  onSent,
}: {
  textarea: RefObject<HTMLTextAreaElement | null>
  onSent: () => void
}) {
  const { answer, drafts, busy, me } = useItemActions()
  const [text, setText] = useDraft(drafts, REVIEW)
  const { ready: comments, old, send } = useSendReview()
  const verdicts = verdictsOf(answer.can)
  const [picked, setPicked] = useState(verdicts[0]?.id)
  const label = useId()
  const verdict = verdicts.find(({ id }) => id === picked) ?? verdicts[0]
  if (!verdict) return null
  const why = verdict.action.blocked?.why
  const words = text.trim()
  const steps = reviewSteps(answer.can, verdict, words, comments)
  const linesGo = steps.some(({ sent }) => sent.length > 0)
  const wordsGo = takesText(verdict.action)
  const staying = [
    words && !wordsGo ? 'your summary' : '',
    comments.length > 0 && !linesGo ? 'your comments on lines' : '',
  ].filter(Boolean)
  const ready =
    !busy &&
    !why &&
    ((!!words && wordsGo) ||
      (!verdict.needsText && (verdict.id === 'approve' || linesGo)))

  const submit = async () => {
    if (!ready) return
    const build = (mine: readonly DraftComment[]) =>
      mine.length === 0 && !(words && wordsGo) && verdict.id !== 'approve'
        ? []
        : reviewSteps(answer.can, verdict, words, mine)
    const isStill = () => (readDrafts(drafts).answers[REVIEW] ?? '') === text
    const isSent = await send(build, isStill, () => {
      if (wordsGo) clearDraft(drafts, REVIEW, text)
    })
    if (isSent) onSent()
  }
  const items = verdicts.map(({ id, name }) => ({ value: id, label: name }))
  return (
    <form
      className="space-y-2"
      onSubmit={(event) => {
        event.preventDefault()
        void submit()
      }}
    >
      <Textarea
        ref={textarea}
        dir="auto"
        aria-label="Summary of the review"
        placeholder={why ?? 'Summarize your review'}
        className="max-h-64"
        disabled={!!busy || !!why}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey)) return
          event.preventDefault()
          if (!event.repeat) void submit()
        }}
      />
      {why || !wordsGo ? null : (
        <WritingHelp
          kind="review"
          name={REVIEW}
          value={text}
          read={readAnswer(drafts, REVIEW)}
          locked={!!busy}
          material={(own, files) =>
            forReview(answer, linesGo ? comments : [], files, own, me)
          }
          onChange={setText}
        />
      )}
      <p className="text-xs text-ink-faint">
        {linesGo
          ? `With ${comments.length === 1 ? '1 comment' : `${comments.length} comments`} on lines. `
          : null}
        {old.length > 0
          ? `${old.length === 1 ? '1 was' : `${old.length} were`} written on an earlier commit and stay${old.length === 1 ? 's' : ''} in the code tab. `
          : null}
        It is for commit <code>{answer.item.branch?.head_sha.slice(0, 7)}</code>
        .
      </p>
      {why ? <p className="text-xs text-warn-strong">{why}</p> : null}
      {staying.length > 0 && !why ? (
        <p role="status" className="text-xs text-warn-strong">
          “{verdict.name}” doesn’t take {staying.join(' and ')} along: that
          stays here. {findAction(answer.can, 'review')?.blocked?.why}
        </p>
      ) : null}
      <div className="flex flex-wrap items-center justify-end gap-2">
        {verdicts.length > 1 ? (
          <>
            <span id={label} className="sr-only">
              What the review comes to
            </span>
            <Select
              items={items}
              value={verdict.id}
              disabled={!!busy}
              onValueChange={(next) => {
                if (next) setPicked(next)
              }}
            >
              <SelectTrigger size="sm" aria-labelledby={label}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {items.map((item) => (
                  <SelectItem key={item.value} value={item.value}>
                    {item.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </>
        ) : null}
        <Button
          type="submit"
          size="sm"
          disabled={!ready}
          data-agent-confirm={
            verdict.id === 'approve' || verdict.action.asks
              ? `${verdict.name} ${answer.item.label} in ${answer.item.scope}`
              : undefined
          }
        >
          {busy
            ? 'Sending…'
            : verdicts.length > 1
              ? 'Submit review'
              : verdict.name}
        </Button>
      </div>
    </form>
  )
}
