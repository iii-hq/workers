// From T3 Code (MIT), see ade/NOTICE.
import { ChevronDown, ChevronUp } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Textarea } from '@/components/shadcn/textarea'
import { SegmentedControl } from '@/components/ui/ModeToggle'
import { clearDraft, REVIEW, useDraft } from '../drafts'
import { useItemActions } from '../item-actions'
import { commentSteps } from '../review-steps'
import { useSendReview } from '../use-send-review'
import { forReview } from '../writing/material'
import { readAnswer, WritingHelp } from '../writing/WritingHelp'
import { STILL_SENDING, textField, type Way } from './actions'
import { DraftCard, Writing } from './LineNotes'
import { ReasonButton } from './ReasonButton'
import { type DraftComment, readDrafts, useDrafts } from './review-drafts'

const comments = (count: number) =>
  `${count} ${count === 1 ? 'comment' : 'comments'}`

/**
 * The comments that wait, below the code: all of them, also those whose lines
 * a push has taken away. Nothing is sent before somebody presses "Send".
 */
export function ReviewBar({
  way,
  writingIsLost,
}: {
  way: Way | null
  /** The comment being written has no line in this diff. */
  writingIsLost: boolean
}) {
  const { drafts: key, busy } = useItemActions()
  const { comments: waiting } = useDrafts(key)
  const { ready, old, send } = useSendReview()
  const [open, setOpen] = useState(false)

  const submit = async (way: Way, choice: Record<string, unknown>) => {
    const summary = way.together ? (readDrafts(key).answers[REVIEW] ?? '') : ''
    const words = summary.trim()
    const along = {
      ...choice,
      ...(words ? { [textField(way.action)]: words } : {}),
    }
    const isSent = await send(
      (mine) => commentSteps(way, mine, along),
      () =>
        !way.together || (readDrafts(key).answers[REVIEW] ?? '') === summary,
      () => clearDraft(key, REVIEW, summary),
    )
    if (isSent) setOpen(false)
  }

  if (waiting.length === 0 && !writingIsLost) return null
  return (
    <section
      aria-label="Your review"
      className="flex max-h-3/5 shrink-0 flex-col border-t border-border bg-panel text-body"
    >
      <div className="flex min-h-10 flex-wrap items-center gap-2 px-3 py-1.5">
        {waiting.length > 0 ? (
          <span>{comments(waiting.length)} not sent</span>
        ) : null}
        {waiting.length > 0 ? (
          <Button
            size="sm"
            variant="secondary"
            className="ml-auto"
            aria-expanded={open}
            onClick={() => setOpen(!open)}
          >
            Finish review
            {open ? <ChevronDown /> : <ChevronUp />}
          </Button>
        ) : null}
      </div>
      {writingIsLost ? <Writing /> : null}
      {open && waiting.length > 0 ? (
        <div className="min-h-0 overflow-y-auto pb-3">
          {waiting.map((draft) => (
            <DraftCard key={draft.id} draft={draft} showPlace />
          ))}
          {old.length > 0 ? (
            <p className="px-3 pb-2 text-xs text-warn">
              {comments(old.length)} written on an earlier commit{' '}
              {old.length === 1 ? 'is' : 'are'} left out.
            </p>
          ) : null}
          {way === null ? (
            <p className="px-3 text-xs text-ink-faint">
              Comments on lines can’t be sent right now. They stay here.
            </p>
          ) : ready.length > 0 ? (
            <SendForm
              way={way}
              comments={ready}
              sending={busy === way.action}
              onSend={(choice) => void submit(way, choice)}
            />
          ) : null}
        </div>
      ) : null}
    </section>
  )
}

function SendForm({
  way: { action, together },
  comments: mine,
  sending,
  onSend,
}: {
  way: Way
  comments: readonly DraftComment[]
  sending: boolean
  onSend: (choice: Record<string, unknown>) => void
}) {
  const { answer, drafts, busy, me } = useItemActions()
  const [text, setText] = useDraft(drafts, REVIEW)
  // Such as whether the review only comments or asks for changes.
  const choice = together
    ? action.needs?.find(({ values }) => values?.length)
    : undefined
  const values = choice?.values?.filter((one) => typeof one === 'string') ?? []
  const [picked, setPicked] = useState(values[0])
  const why =
    action.blocked?.why ?? (busy && !sending ? STILL_SENDING : undefined)
  return (
    <form
      className="flex flex-col gap-2 px-3"
      onSubmit={(event) => event.preventDefault()}
    >
      {together ? (
        <Textarea
          value={text}
          aria-label="Summary of the review"
          placeholder="Summary, if you like"
          dir="auto"
          onChange={(event) => setText(event.currentTarget.value)}
        />
      ) : null}
      {together && !action.blocked ? (
        <WritingHelp
          kind="review"
          name={REVIEW}
          value={text}
          read={readAnswer(drafts, REVIEW)}
          locked={!!busy}
          material={(own, files) => forReview(answer, mine, files, own, me)}
          onChange={setText}
        />
      ) : null}
      {choice && values.length > 1 ? (
        <SegmentedControl
          variant="radio"
          aria-label={choice.name}
          value={picked}
          onChange={setPicked}
          options={values.map((value) => ({
            value,
            label:
              action.choices?.find(({ id }) => id === value)?.name ?? value,
          }))}
        />
      ) : null}
      <div className="flex flex-wrap items-center justify-end gap-2">
        {why ? (
          <span aria-hidden className="text-xs text-ink-faint">
            {why}
          </span>
        ) : null}
        <ReasonButton
          size="sm"
          disabled={sending}
          why={why}
          onClick={() => onSend(choice ? { [choice.field]: picked } : {})}
        >
          {sending ? 'Sending…' : `Send ${comments(mine.length)}`}
        </ReasonButton>
      </div>
    </form>
  )
}
