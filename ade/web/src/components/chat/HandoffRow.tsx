/*
 * From T3 Code (`HandoffRow` and `HandoffEndpoint` in
 * `apps/web/src/components/chat/V2LifecycleRow.tsx`). Changed here: the
 * harness's own logo and name stand before the model, as text and not in a
 * tooltip, since the whole line is one button; the line says how the handover
 * stands; and a pending one says what its message will do, and can be taken
 * back there.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { ArrowLeftRight } from '@iii-workers/icons'
import { useContext, useId, useLayoutEffect, useRef } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  BUILT_IN_CATALOG,
  DEFAULT_HARNESS_ID,
  type HarnessCatalog,
  type HarnessEntry,
  harnessEntry,
} from '@/lib/harnesses'
import type {
  EarlierCount,
  Handover,
  HandoverAgent,
  HandoverState,
  LeftBehind,
} from '@/lib/sessions/handover'
import {
  canConfirmMove,
  type HandoverQuestion,
} from '@/lib/sessions/pending-handover'
import { counted, HandoffDetails, leftBehindWords } from './HandoffDetails'
import { HandoffEndpoints } from './HandoffEndpoints'
import { ReplyHarnessContext } from './reply-harness'
import { TimelineSystemDivider } from './TimelineSystemDivider'

const LABEL: Record<HandoverState, string> = {
  handing_over: 'Handing over',
  done: 'Handed over',
  failed: 'Handover failed',
}

/** The harness under the name it had at the time of the move. */
function harnessThen(
  catalog: HarnessCatalog,
  id: string,
  agent: HandoverAgent,
): HarnessEntry {
  const entry = harnessEntry(catalog, id)
  return agent.name ? { ...entry, name: agent.name } : entry
}

/** One move of the chat to another harness: from whom to whom, and whether
 * the new agent has read the earlier messages. */
export function HandoffRow({
  from,
  to,
  handover,
  sentence,
  sessionId,
}: {
  from: string
  to: string
  handover: Handover
  /** The harness's own sentence about the move. */
  sentence: string
  /** The chat the line stands in; without it the text can't be read. */
  sessionId?: string
}) {
  const catalog = useContext(ReplyHarnessContext)?.catalog ?? BUILT_IN_CATALOG
  const source = harnessThen(catalog, from, handover.oldAgent)
  const target = harnessThen(catalog, to, handover.newAgent)
  const failed = handover.state === 'failed'
  return (
    <div data-handover={handover.state}>
      <TimelineSystemDivider
        label={LABEL[handover.state]}
        icon={ArrowLeftRight}
        tone={failed ? 'danger' : 'neutral'}
        detail={
          <HandoffEndpoints
            source={source}
            target={target}
            oldAgent={handover.oldAgent}
            newAgent={handover.newAgent}
          />
        }
        note={
          failed
            ? failureNote(handover, source, target, (id) =>
                id === source.id
                  ? source.name
                  : id === target.id
                    ? target.name
                    : harnessEntry(catalog, id).name,
              )
            : null
        }
      >
        <HandoffDetails
          handover={handover}
          source={source.name}
          target={target.name}
          sentence={sentence}
          sessionId={sessionId}
        />
      </TimelineSystemDivider>
    </div>
  )
}

export interface PendingHandoffRowProps {
  /** The agent that has the chat, and the one picked for the next message. */
  source: HarnessEntry
  target: HarnessEntry
  oldAgent: HandoverAgent
  newAgent: HandoverAgent
  /** Who serves the picked model, when that says more than the agent's name. */
  company?: string
  /** How much goes along, when known. */
  earlier?: EarlierCount
  /** What the page knows that was chosen for a chat of iii's and stays there. */
  leftBehind?: Exclude<LeftBehind, 'hooks'>[]
  /** What changes about what the chat asks before it acts, in a sentence. */
  permissions?: string
  /** What the person has to agree to first; holds `permissions`. */
  question?: HandoverQuestion
  /** The yes to it; absent while that can't be given. */
  onAgree?: () => void
  /** Takes the pick back; absent while that can't be done. */
  onStay?: () => void
}

/** A handover that counts with the next message, at the end of the chat. */
export function PendingHandoffRow({
  source,
  target,
  oldAgent,
  newAgent,
  company,
  earlier,
  leftBehind = [],
  permissions,
  question,
  onAgree,
  onStay,
}: PendingHandoffRowProps) {
  const questionId = useId()
  const who = company ? `${target.name} (${company})` : target.name
  const part = earlier
    ? [
        counted(earlier.messages, 'message'),
        ...(earlier.calls ? [counted(earlier.calls, 'call')] : []),
      ].join(' and ')
    : 'the messages'
  const omitted = earlier?.leftOut
    ? ` ${counted(earlier.leftOut, 'item')} ${earlier.leftOut === 1 ? 'is' : 'are'} left out for size.`
    : ''
  return (
    <div data-handover="pending">
      <TimelineSystemDivider
        label="Handover pending"
        icon={ArrowLeftRight}
        detail={
          <HandoffEndpoints
            source={source}
            target={target}
            oldAgent={oldAgent}
            newAgent={newAgent}
          />
        }
        note={
          <>
            {`${who} gets ${part} from this chat with your next message.${omitted} ${staysBehind(source, leftBehind, oldAgent.profile)}`}
            {question ? (
              <>
                {' '}
                <span id={questionId} className="block text-ink">
                  {question.sentence}
                </span>
              </>
            ) : permissions ? (
              ` ${permissions}`
            ) : null}
          </>
        }
        action={
          <>
            <Button
              variant="secondary"
              size="sm"
              className="pointer-coarse:min-h-11"
              disabled={!onStay}
              onClick={onStay}
            >
              Stay with {source.name}
            </Button>
            {canConfirmMove(question) ? (
              <AgreeButton
                key={question.id}
                question={question.sentence}
                describedBy={questionId}
                onAgree={onAgree}
              />
            ) : null}
          </>
        }
      />
    </div>
  )
}

/** What comes sooner was meant for what was there before. */
const PAUSE_MS = 700

/** The yes. A click right after the question came or changed was for another
 *  button or question, so it is none. */
function AgreeButton({
  question,
  describedBy,
  onAgree,
}: {
  question: string
  describedBy: string
  onAgree?: () => void
}) {
  const readFrom = useRef(0)
  // biome-ignore lint/correctness/useExhaustiveDependencies: each question starts the pause again.
  useLayoutEffect(() => {
    readFrom.current = Date.now() + PAUSE_MS
  }, [question])
  return (
    <Button
      variant="secondary"
      size="sm"
      className="pointer-coarse:min-h-11"
      aria-describedby={describedBy}
      disabled={!onAgree}
      onClick={() => {
        if (Date.now() >= readFrom.current) onAgree?.()
      }}
    >
      Agree
    </Button>
  )
}

/** What does not go along. Hooks are named for every chat of iii's: whether
 *  one is set for this chat, the page doesn't know. */
function staysBehind(
  source: HarnessEntry,
  leftBehind: LeftBehind[],
  profile?: string,
): string {
  if (source.id !== DEFAULT_HARNESS_ID)
    return `${source.name}’s memory of this chat ends, and so does what you always allowed in it. A command it left running may go on.`
  const words = [
    ...leftBehindWords(leftBehind, profile),
    'any hooks of this chat',
  ]
  const list = new Intl.ListFormat('en-GB').format(words)
  return `${list.charAt(0).toUpperCase()}${list.slice(1)} stay with ${source.name}, and what you always allowed in this chat ends.`
}

/** Why it failed, and who has the chat. */
function failureNote(
  { moved, now, reason }: Handover,
  source: HarnessEntry,
  target: HarnessEntry,
  nameOf: (id: string) => string,
): string {
  const where = moved
    ? now
      ? `The chat went to ${nameOf(now)}.`
      : null
    : now
      ? `The chat stayed with ${nameOf(now)}.`
      : `It is not known whether the chat is with ${source.name} or ${target.name}: its next message shows it.`
  const why = reason && !/[.!?…]$/.test(reason) ? `${reason}.` : reason
  return [why, where].filter(Boolean).join(' ')
}
