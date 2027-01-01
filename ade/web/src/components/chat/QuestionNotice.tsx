import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  MessageCircleQuestionMark,
  X,
} from '@iii-workers/icons'
import { useId, useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { Tray, TrayButton } from '@/components/ui/TrayButton'
import type { QuestionJumps } from './question-jump'
import type { AwaitingQuestion } from './use-awaiting-questions'

/** What the notice says: how many question cards wait on the person. Short
 *  enough to stay on one line in a narrow pane. */
export function questionNoticeText(count: number): string {
  return count === 1 ? '1 unanswered question' : `${count} unanswered questions`
}

export interface QuestionNoticeState {
  /** Message id of the card `jumps.next` lands on. */
  next: string | null
  /** Which way that card is from the viewport. */
  direction: 'up' | 'down'
  jumps: QuestionJumps
}

/**
 * The composer tray's notice for question cards the person has not
 * answered, shown while any of them is scrolled out of view. The person is
 * looking at the composer when the agent stops to ask, so it sits there, in
 * flow, rather than over the transcript.
 *
 * The row walks the cards in order: each click lands on the next one,
 * wrapping after the last. With more than one, the chevron opens the list of
 * what each card asks, so any of them is one click away.
 *
 * An X clears one question the person knows has gone stale: its card
 * closes as dismissed, and only an agent that waits for it is told. One that
 * has to be answered has none. With one question it
 * sits on the row; with several, each row of the list has its own, so an X
 * never takes more than the question it sits beside.
 *
 * Always mounted: the status line stays in the accessibility tree, so a
 * screen reader hears the notice appear and its count change while focus
 * stays in the composer. Only the words are announced, not the controls.
 */
export function QuestionNotice({
  questions,
  notice,
  onDismiss,
  error,
}: {
  questions: readonly AwaitingQuestion[]
  notice: QuestionNoticeState | null
  /** Close this question without an answer. */
  onDismiss?: (question: AwaitingQuestion) => void
  /** Why the last dismissal failed, shown under the row. */
  error?: string | null
}) {
  const [listOpen, setListOpen] = useState(false)
  const listId = useId()
  const count = questions.length
  const text = notice && count > 0 ? questionNoticeText(count) : ''
  const Arrow = notice?.direction === 'down' ? ArrowDown : ArrowUp
  const several = count > 1
  const showList = several && listOpen
  return (
    <>
      <p role="status" aria-live="polite" className="sr-only">
        {text}
      </p>
      {notice && count > 0 ? (
        <Tray
          className="mb-1"
          data-question-notice=""
          // Keep focus where it is: in a phone layout the composer folds its
          // toolbar when it blurs, the tray shifts down under the pointer
          // mid-press and the click lands on the transcript instead. The
          // composer's own buttons do the same.
          onPointerDown={(event) => {
            if ((event.target as Element).closest('button'))
              event.preventDefault()
          }}
        >
          <div className="flex min-w-0 items-center pr-1">
            <TrayButton
              data-question-jump=""
              className="flex-1"
              onClick={notice.jumps.next}
              icon={<MessageCircleQuestionMark className="size-4" />}
              trailing={
                <>
                  {several ? 'Next' : 'Show'}
                  <Arrow aria-hidden="true" className="size-4" />
                </>
              }
            >
              {text}
            </TrayButton>
            {several ? (
              <IconButton
                className={TOUCH_TARGET}
                label={showList ? 'Hide the questions' : 'List the questions'}
                aria-expanded={showList}
                aria-controls={showList ? listId : undefined}
                onClick={() => setListOpen((open) => !open)}
              >
                <ChevronDown
                  aria-hidden="true"
                  className="size-4 transition-transform duration-(--motion-duration-control) data-[open]:rotate-180"
                  data-open={showList ? '' : undefined}
                />
              </IconButton>
            ) : null}
            {onDismiss && !several && !questions[0].needsAnswer ? (
              <DismissButton
                id={questions[0].messageId}
                onClick={() => onDismiss(questions[0])}
              />
            ) : null}
          </div>
          {showList ? (
            <ul
              id={listId}
              aria-label="Unanswered questions"
              className="max-h-48 overflow-y-auto border-t border-border"
              onKeyDown={(event) => {
                if (event.key !== 'Escape') return
                event.stopPropagation()
                setListOpen(false)
              }}
            >
              {questions.map((question, index) => (
                <li
                  key={question.messageId}
                  className="flex min-w-0 items-center pr-1"
                >
                  <TrayButton
                    data-question-jump-to={question.messageId}
                    className="flex-1"
                    onClick={() => notice.jumps.jumpTo(question.messageId)}
                    icon={
                      <span className="w-4 text-center tabular-nums">
                        {index + 1}
                      </span>
                    }
                    trailing={
                      question.questionCount > 1
                        ? `+${question.questionCount - 1} more`
                        : undefined
                    }
                  >
                    <span className="line-clamp-1">
                      {question.header ? (
                        <span className="text-ink-faint">
                          {question.header} ·{' '}
                        </span>
                      ) : null}
                      {question.title}
                    </span>
                  </TrayButton>
                  {onDismiss && !question.needsAnswer ? (
                    <DismissButton
                      id={question.messageId}
                      onClick={() => onDismiss(question)}
                    />
                  ) : null}
                </li>
              ))}
            </ul>
          ) : null}
          {error ? (
            <p
              role="alert"
              className="border-t border-border px-3 py-2 text-sm text-destructive"
            >
              {error}
            </p>
          ) : null}
        </Tray>
      ) : null}
    </>
  )
}

/** The tray's icon controls match its rows: 44px in a narrow pane. */
const TOUCH_TARGET = 'size-control-touch @2xl:size-control-md'

/** One question's X: dismiss it without an answer. */
function DismissButton({ id, onClick }: { id: string; onClick: () => void }) {
  return (
    <IconButton
      className={TOUCH_TARGET}
      data-question-dismiss={id}
      label="Dismiss question"
      tooltip="Dismiss without answering"
      onClick={onClick}
    >
      <X aria-hidden="true" className="size-4" />
    </IconButton>
  )
}
