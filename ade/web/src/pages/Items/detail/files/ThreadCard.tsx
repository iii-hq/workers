// From T3 Code (MIT), see ade/NOTICE.
import { Circle, CircleCheck } from '@iii-workers/icons'
import { useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { Age, PersonLabel } from '../../list/presentation'
import type { ItemAction, Talk, TalkReply } from '../../types'
import { Also } from '../Also'
import { findAction, whyNotHere } from '../allowed-actions'
import { clearDraft, useDraft } from '../drafts'
import { InternalMark } from '../InternalMark'
import { useItemActions } from '../item-actions'
import { SaidText } from '../SaidText'
import { hiddenAs } from '../talk-order'
import { forAnswer } from '../writing/material'
import { readAnswer, WritingHelp } from '../writing/WritingHelp'
import { STILL_SENDING, textField } from './actions'
import { CommentForm } from './CommentForm'
import { OpenThere } from './OpenThere'
import { ReasonButton } from './ReasonButton'
import { readDrafts } from './review-drafts'

export const CARD =
  'mx-3 my-2 rounded-lg border border-border bg-panel p-3 text-body text-ink'

/** One conversation: under its line, or in the list of those without one. */
export function ThreadCard({ thread }: { thread: Talk }) {
  const {
    answer: item,
    drafts,
    busy,
    me,
    save,
    start,
  } = useItemActions()
  const [written, setWritten] = useDraft(drafts, thread.id)
  const [open, setOpen] = useState(!thread.resolved)
  const [writing, setWriting] = useState(written !== '')
  const waits = busy ? STILL_SENDING : undefined
  const reply = findAction(thread.can, 'comment')
  const resolve = findAction(thread.can, 'resolve')
  const said: TalkReply[] = [thread, ...(thread.replies ?? [])]
  const missing = thread.more ?? 0
  const count = said.length + missing

  const answer = (action: ItemAction) => {
    const extra = { [textField(action)]: written.trim() }
    const still = () =>
      readDrafts(drafts).answers[thread.id] === written ? extra : null
    return save(action, still, thread.id, () => {
      clearDraft(drafts, thread.id, written)
      setWriting(false)
    })
  }

  return (
    <div className={CARD}>
      <div className="flex flex-wrap items-center gap-2 text-xs text-ink-faint">
        {thread.resolved ? (
          <CircleCheck aria-hidden className="size-4 text-ok" />
        ) : (
          <Circle aria-hidden className="size-4" />
        )}
        <Pressable
          className="rounded-sm hover:text-ink"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          {thread.resolved ? 'Resolved' : 'Open'} · {count}{' '}
          {count === 1 ? 'comment' : 'comments'}
        </Pressable>
        {thread.on?.outdated ? <span>Outdated</span> : null}
        {resolve ? (
          <ReasonButton
            size="xs"
            variant="ghost"
            className="ml-auto"
            why={resolve.blocked?.why ?? waits}
            onClick={() => start(resolve, thread.id)}
          >
            {thread.resolved ? 'Open again' : 'Resolve'}
          </ReasonButton>
        ) : null}
      </div>
      {open ? (
        <div className="mt-2 flex flex-col gap-3">
          {said.map((one) => (
            <article key={one.id} className="min-w-0">
              <div className="flex items-center gap-2 text-xs text-ink-faint">
                <PersonLabel person={one.who} />
                <Age at={one.at} />
                <InternalMark entry={one} />
              </div>
              <Said {...one} />
            </article>
          ))}
          {missing > 0 ? (
            <p className="text-xs text-ink-faint">
              {missing} more {missing === 1 ? 'answer' : 'answers'} not loaded.{' '}
              <OpenThere />
            </p>
          ) : null}
        </div>
      ) : null}
      {open && reply ? (
        <div className="mt-2">
          {writing ? <Also action={reply} className="mb-1.5" /> : null}
          {writing ? (
            <CommentForm
              label="Answer to this conversation"
              submit="Answer"
              text={written}
              onText={setWritten}
              why={whyNotHere(reply) ?? waits}
              help={
                reply.blocked ? null : (
                  <WritingHelp
                    kind="comment"
                    name={thread.id}
                    value={written}
                    read={readAnswer(drafts, thread.id)}
                    locked={!!busy}
                    material={(own) => forAnswer(item, thread, own, me)}
                    onChange={setWritten}
                  />
                )
              }
              onCancel={() => setWriting(false)}
              onSubmit={() => void answer(reply)}
            />
          ) : (
            <ReasonButton
              size="xs"
              variant="ghost"
              why={whyNotHere(reply)}
              onClick={() => setWriting(true)}
            >
              {written ? 'Go on with your answer' : 'Answer'}
            </ReasonButton>
          )}
        </div>
      ) : null}
    </div>
  )
}

function Said({ body, hidden }: Pick<TalkReply, 'body' | 'hidden'>) {
  const why = hiddenAs({ hidden })
  if (why) return <p className="mt-1 text-xs text-ink-faint">{why}</p>
  return body ? <SaidText text={body} className="mt-1 text-body" /> : null
}
