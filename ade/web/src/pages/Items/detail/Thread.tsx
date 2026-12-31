// From T3 Code (MIT), see ade/NOTICE.
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Textarea } from '@/components/shadcn/textarea'
import { Hint } from '../list/hint'
import type { Talk } from '../types'
import { Also } from './Also'
import { findAction, whyNotHere } from './allowed-actions'
import { clearDraft, useDraft } from './drafts'
import { textField } from './files/actions'
import { dropAnswer, readDrafts, useDrafts } from './files/review-drafts'
import { useItemActions } from './item-actions'
import { SaidBody, SaidHead } from './Said'
import { ServiceLink } from './ServiceLink'
import { hiddenAs } from './talk-order'
import { forAnswer } from './writing/material'
import { readAnswer, WritingHelp } from './writing/WritingHelp'

/** Resolves a thread, or opens it again. */
export function ResolveButton({ thread }: { thread: Talk }) {
  const { busy, start } = useItemActions()
  const resolve = findAction(thread.can, 'resolve')
  if (!resolve) return null
  const why = resolve.blocked?.why
  const label = thread.resolved ? 'Unresolve' : 'Resolve'
  const button = (
    <Button
      size="xs"
      variant="quiet"
      aria-disabled={why ? true : undefined}
      aria-description={why}
      disabled={!!busy}
      onClick={why ? undefined : () => start(resolve, thread.id)}
    >
      {label}
    </Button>
  )
  return why ? <Hint label={why}>{button}</Hint> : button
}

function AnswerForm({ thread }: { thread: Talk }) {
  const { answer: item, drafts, busy, me, save } = useItemActions()
  const [text, setText] = useDraft(drafts, thread.id)
  const [opened, setOpened] = useState(false)
  const answer = findAction(thread.can, 'comment')
  if (!answer) return null
  const why = whyNotHere(answer)
  if (!opened && !text) {
    const button = (
      <Button
        size="xs"
        variant="quiet"
        aria-disabled={why ? true : undefined}
        aria-description={why}
        onClick={why ? undefined : () => setOpened(true)}
      >
        Answer
      </Button>
    )
    return why ? <Hint label={why}>{button}</Hint> : button
  }
  const send = async () => {
    if (!text.trim() || busy || why) return
    const extra = { [textField(answer)]: text.trim() }
    const still = () =>
      readDrafts(drafts).answers[thread.id] === text ? extra : null
    await save(answer, still, thread.id, () => {
      clearDraft(drafts, thread.id, text)
      setOpened(false)
    })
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
        autoFocus={opened}
        dir="auto"
        aria-label="Answer"
        placeholder={why ?? 'Answer'}
        className="max-h-64"
        disabled={!!busy}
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
          name={thread.id}
          value={text}
          read={readAnswer(drafts, thread.id)}
          locked={!!busy}
          material={(own) => forAnswer(item, thread, own, me)}
          onChange={setText}
        />
      )}
      <Also action={answer} />
      <div className="flex justify-end gap-2">
        <Button
          size="xs"
          variant="ghost"
          disabled={!!busy}
          onClick={() => {
            dropAnswer(drafts, thread.id)
            setOpened(false)
          }}
        >
          Discard
        </Button>
        <Button
          type="submit"
          size="xs"
          disabled={!!busy || !!why || !text.trim()}
        >
          {busy ? 'Sending…' : 'Answer'}
        </Button>
      </div>
    </form>
  )
}

/** The answers under the first comment of a thread, and a place for one. */
export function Answers({ thread }: { thread: Talk }) {
  const { edits = {} } = useDrafts(useItemActions().drafts)
  const { more } = thread
  return (
    <div className="space-y-3">
      {thread.replies?.length ? (
        <ol className="ml-2 space-y-3 border-l border-border pl-3">
          {thread.replies.map((reply) => (
            <li key={reply.id} className="min-w-0">
              <SaidHead entry={reply}>
                {hiddenAs(reply) ? <span>{hiddenAs(reply)}</span> : null}
              </SaidHead>
              {hiddenAs(reply) ? (
                <details
                  open={reply.id in edits || undefined}
                  className="mt-1 text-xs text-ink-faint"
                >
                  <summary>Show it</summary>
                  <SaidBody entry={reply} className="mt-1" />
                </details>
              ) : (
                <SaidBody entry={reply} className="mt-1.5" />
              )}
            </li>
          ))}
        </ol>
      ) : null}
      {more ? (
        <p className="flex flex-wrap items-center gap-x-2 text-xs text-ink-faint">
          {more === 1 ? '1 more answer isn’t' : `${more} more answers aren’t`}{' '}
          loaded.
          <ServiceLink size="xs" variant="link">
            Read them there
          </ServiceLink>
        </p>
      ) : null}
      <AnswerForm thread={thread} />
    </div>
  )
}
