import {
  Ban,
  Check,
  CircleCheck,
  CircleMinus,
  CircleQuestionMark,
  Clock,
  Loader2,
  ShieldCheck,
  SkipForward,
  TriangleAlert,
} from '@iii-workers/icons'
import { type ReactNode, useId, useState } from 'react'
import { CallRowChevron, CallRowText } from '@/components/function-call/CallRow'
import { Button } from '@/components/shadcn/button'
import { Pressable } from '@/components/ui/Pressable'
import type { AskEntry } from '@/lib/backend/ask-entries'
import { questionCardsIn } from '@/lib/chat-activity'
import { errText } from '@/lib/errors'
import { cn } from '@/lib/utils'
import type { FunctionCallMessage } from '@/types/chat'
import { AskRequestBody } from './AskRequest'
import {
  type AskOutcomeWords,
  answeredWhere,
  answerWords,
  askOutcome,
  type OutcomeGlyph,
} from './ask-outcome'
import { type AskNeed, askNeedKey, askWords, needShape } from './needs-you'
import { RequestCard, WaitingRow } from './RequestCard'
import { useNeedsYouContext } from './use-needs-you'

// viewport: phone chrome — the row under a thumb vs a pointer; see
// viewport-breakpoint-conformance.test.ts.

const GLYPH: Record<OutcomeGlyph, ReactNode> = {
  allowed: <Check className="size-4 text-ok" />,
  always: <ShieldCheck className="size-4 text-ok" />,
  denied: <Ban className="size-4 text-ink-faint" />,
  answered: <CircleQuestionMark className="size-4 text-ink-faint" />,
  skipped: <SkipForward className="size-4 text-ink-faint" />,
  withdrawn: <CircleMinus className="size-4 text-ink-faint" />,
  expired: <Clock className="size-4 text-ink-faint" />,
  elsewhere: <CircleCheck className="size-4 text-ink-faint" />,
  sending: (
    <Loader2 className="size-4 animate-spin text-ink-faint motion-reduce:animate-none" />
  ),
}

/**
 * A card of `harness::ask` in the transcript. Waiting, it shows what is asked
 * and the bar at the foot of the chat answers it; settled, it is one row that
 * says how it ended. `children` draws a card whose record the harness no
 * longer has, or never had.
 */
export function AskCard({
  message,
  children,
}: {
  message: FunctionCallMessage
  children: ReactNode
}) {
  const needsYou = useNeedsYouContext()
  const questionId = questionCardsIn([message])[0]?.questionId
  const entry = questionId ? needsYou?.entryOf(questionId) : undefined
  if (!needsYou || !entry) return children
  const attributes = {
    'data-message-id': message.id,
    'data-message-role': 'function-call',
    'data-function-id': message.functionId,
  }
  const outcome = askOutcome(entry)
  if (outcome)
    return <OutcomeRow {...attributes} entry={entry} outcome={outcome} />
  const key = askNeedKey(entry)
  const at = needsYou.needs.findIndex((need) => need.key === key)
  const need = needsYou.needs[at]
  // Nothing here can answer it: the worker's own card still can.
  if (need?.kind !== 'ask' || !needsYou.canAnswer(need)) return children
  const words = askWords(entry)
  const who = needsYou.whoAsks(need)
  const active = needsYou.active?.key === key
  const asks = needShape(need) === 'questions' && !entry.trust
  if (!active || (asks && !entry.terminal?.dialog))
    return (
      <WaitingRow
        {...attributes}
        words={words}
        detail={
          active
            ? `${words.kind} · Answer it below`
            : [
                `Waiting · ${at + 1} of ${needsYou.needs.length}`,
                who ? `Sub-agent · ${who}` : null,
              ]
                .filter(Boolean)
                .join(' · ')
        }
        onClick={() => needsYou.select(key)}
      />
    )
  return (
    <RequestCard
      {...attributes}
      words={words}
      who={who}
      tabIndex={-1}
      aria-label={`action required: ${words.title}`}
    >
      <AskRequestBody need={need} />
    </RequestCard>
  )
}

/** One line that says how a request ended; opened, what was asked. */
function OutcomeRow({
  entry,
  outcome,
  ...props
}: {
  entry: AskEntry
  outcome: AskOutcomeWords
}) {
  const [open, setOpen] = useState(false)
  const bodyId = useId()
  const where = answeredWhere(entry)
  const need: AskNeed = {
    kind: 'ask',
    key: askNeedKey(entry),
    entry,
    askedAt: entry.askedAt ?? 0,
  }
  const exact = !!(entry.permission || entry.trust || entry.heldMessage)
  return (
    <section
      {...props}
      data-request-outcome={outcome.glyph}
      className="function-call-surface chat-tool-row"
    >
      <div className="chat-tool-row__head">
        <Pressable
          data-message-action="toggle"
          aria-expanded={open}
          aria-controls={open ? bodyId : undefined}
          onClick={() => setOpen((value) => !value)}
          className="chat-tool-row__main"
        >
          <span
            aria-hidden="true"
            className="chat-tool-row__status flex size-4 items-center justify-center"
          >
            {GLYPH[outcome.glyph]}
          </span>
          <CallRowText title={outcome.title} detail={outcome.detail} />
          <CallRowChevron open={open} />
        </Pressable>
      </div>
      {outcome.note ? (
        <p className="ml-6.5 border-l-2 border-edge py-0.5 pl-3 text-sm text-pretty wrap-anywhere whitespace-pre-line text-ink-faint">
          {outcome.note}
        </p>
      ) : null}
      {entry.relay?.state === 'failed' ? <RelayFailed entry={entry} /> : null}
      {open ? (
        <div
          id={bodyId}
          className={cn(
            'chat-tool-row__body flex flex-col gap-2.5 pt-1',
            // The boxes of a request bring their own side margin.
            exact && '-mr-3',
          )}
        >
          {exact ? (
            <div className="-ml-3 flex flex-col gap-2.5">
              <AskRequestBody need={need} />
            </div>
          ) : (
            entry.questions.map((question, index) => (
              <div
                // biome-ignore lint/suspicious/noArrayIndexKey: a card's questions never move, and two can share a header.
                key={index}
                className="flex flex-col gap-0.5 text-sm"
              >
                <p className="text-pretty wrap-anywhere text-ink">
                  {question.question}
                </p>
                <p className="text-pretty wrap-anywhere text-ink-faint">
                  {entry.answers?.[index]
                    ? answerWords(entry.answers[index])
                    : question.options.map((option) => option.label).join(', ')}
                </p>
              </div>
            ))
          )}
          {where ? <p className="text-body text-ink-faint">{where}</p> : null}
        </div>
      ) : null}
    </section>
  )
}

/** Answered here, and its harness did not take it: it still waits over there. */
function RelayFailed({ entry }: { entry: AskEntry }) {
  const needsYou = useNeedsYouContext()
  const retry = needsYou?.retryRelay
  const [state, setState] = useState<{ sending?: boolean; error?: string }>({})
  return (
    <div
      role="alert"
      className="mt-1 ml-6.5 flex min-w-0 items-start gap-2 text-sm"
    >
      <TriangleAlert
        aria-hidden="true"
        className="mt-0.5 size-4 shrink-0 text-alert"
      />
      <span className="min-w-0 flex-1 wrap-anywhere">
        Your answer did not reach the agent, which still waits.
        {state.error || entry.relay?.detail
          ? ` ${state.error ?? entry.relay?.detail}`
          : ''}
      </span>
      {retry ? (
        <Button
          variant="secondary"
          size="touch"
          className="-my-2 sm:my-0 sm:h-control-sm"
          disabled={state.sending}
          onClick={() => {
            setState({ sending: true })
            retry(entry).then(
              () => setState({}),
              (error) => setState({ error: errText(error) }),
            )
          }}
        >
          {state.sending ? 'Sending…' : 'Try again'}
        </Button>
      ) : null}
    </div>
  )
}
