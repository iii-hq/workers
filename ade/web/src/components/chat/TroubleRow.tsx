import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { ChevronDown } from '@iii-workers/icons'
import { type ReactNode, useId, useRef, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import {
  classifyTurnFailure,
  type TurnFailureCategory,
} from '@/lib/turn-failure'
import { formatReplyClock } from '@/lib/turn-summary'
import type { ModelTrouble, SystemMessage } from '@/types/chat'
import { FAILURE_ICON } from './failure-icon'
import { useToolList } from './use-tool-list'

/** What went wrong, once it is over: the card's words are about now. */
function pastTitle(
  category: TurnFailureCategory,
  code: string,
  provider: string | undefined,
): string {
  const name = provider ?? 'The provider'
  const inside = provider ?? 'the provider'
  switch (category) {
    case 'connection':
      return BROKE_OFF.has(code)
        ? `The reply from ${inside} broke off`
        : `${name} didn’t answer`
    case 'rate-limit':
      return `${name} was busy`
    case 'usage-limit':
      return `Usage limit of ${inside}`
    case 'auth':
      return `${name} didn’t accept the sign-in or key`
    case 'billing':
      return `No credit left at ${inside}`
    case 'rejected':
      return `${name} rejected the request`
    case 'configuration':
      return code === 'router/stream_timeout'
        ? 'The reply ran past the time limit'
        : NOT_SET_UP.has(code)
          ? `${name} wasn’t set up`
          : `${name} couldn’t take the request`
    case 'account':
      return 'The account was gone'
    case 'context':
      return 'The chat was too long for the model'
    case 'preparing':
      return 'The chat was still being prepared'
    case 'internal':
      return 'iii failed'
    default:
      return 'The reply didn’t finish'
  }
}

const BROKE_OFF = new Set([
  'router/stream_incomplete',
  'router/stream_idle_timeout',
  'router/provider_transient',
])
const NOT_SET_UP = new Set([
  'router/not_configured',
  'router/unknown_provider',
  'router/no_provider_for_model',
])

/** What comes next stands first: a narrow chat cuts off the end. */
function troubleTime(trouble: ModelTrouble, cardInSight: boolean): string {
  const { state, events, since, until, carriesOnAt } = trouble
  const start = formatReplyClock(since)
  const times = events.length > 1 ? `${events.length} times` : ''
  if (state === 'over') {
    // When it began is behind the click.
    const end = until === null ? start : `until ${formatReplyClock(until)}`
    return times ? `${times}, ${end}` : end
  }
  const next =
    state === 'needs-you'
      ? 'not tried again'
      : carriesOnAt === null
        ? 'trying again'
        : `goes on at ${formatReplyClock(carriesOnAt)}`
  const often = times ? `${times} since ${start}` : `since ${start}`
  return cardInSight ? often : `${next}, ${often}`
}

/**
 * A spell of trouble around the model as one line among the calls
 * (`lib/model-trouble.ts`): what it is, how often, since when and what comes
 * next. A click shows each time with the provider's own words, and the whole
 * card of the last failure where nothing is tried any more. That card is in
 * sight by itself (`cardInSight`) while somebody has to put something right.
 *
 * One component for all of it: a list somebody opened stays open when the last
 * try fails.
 */
export function TroubleRow({
  message,
  trouble,
  providerName,
  lastFailure,
  card,
  cardInSight,
}: {
  message: SystemMessage
  trouble: ModelTrouble
  /** As people name it; `undefined` where no record does. */
  providerName: string | undefined
  /** The failure `card` is about, which the list then leaves out. */
  lastFailure: SystemMessage | undefined
  card: ReactNode
  cardInSight: boolean
}) {
  useDateTimeFormat()
  const [open, setOpen] = useState(false)
  const listId = useId()
  const listRef = useRef<HTMLDivElement>(null)
  const list = useToolList(listRef, null)
  const { state, category, events } = trouble
  const Icon = FAILURE_ICON[category]
  const newest = events[events.length - 1]
  const title =
    state === 'over'
      ? pastTitle(category, newest.technicalDetails?.code ?? '', providerName)
      : classifyTurnFailure(newest, { providerName }).title
  const isCardOpen = card !== null && state === 'needs-you'
  const listed = isCardOpen
    ? events.filter((event) => event !== lastFailure)
    : events
  const time = troubleTime(trouble, cardInSight)
  return (
    <article
      className="chat-tool-group"
      data-message-role="model-trouble"
      data-message-id={message.id}
      data-trouble={state}
      data-expanded={open}
    >
      {cardInSight && listed.length === 0 ? null : (
        <Pressable
          aria-expanded={open}
          aria-controls={open ? listId : undefined}
          onClick={() => setOpen((was) => !was)}
          className="chat-tool-group__head"
        >
          <Icon
            aria-hidden
            className={
              state === 'needs-you' && !cardInSight
                ? 'size-4 shrink-0 text-alert'
                : 'size-4 shrink-0'
            }
          />
          {/* The card says what it is. */}
          {cardInSight ? (
            <span className="min-w-0 truncate" data-trouble-time="">
              {time}
            </span>
          ) : (
            <>
              {/* What it was is read in full before anything of the time. */}
              <span className="min-w-0 truncate">{title}</span>
              <span
                className="min-w-0 shrink-999 truncate text-xs text-ink-ghost"
                data-trouble-time=""
              >
                {time}
              </span>
            </>
          )}
          <ChevronDown
            aria-hidden
            className="chat-tool-group__chevron size-4"
          />
        </Pressable>
      )}
      {open && (listed.length > 0 || !cardInSight) ? (
        <div id={listId}>
          {listed.length > 0 ? (
            <div
              ref={listRef}
              className="chat-tool-group__list"
              onScroll={list.onScroll}
            >
              {listed.map((event) => (
                <TroubleEvent key={event.id} event={event} />
              ))}
            </div>
          ) : null}
          {isCardOpen && !cardInSight ? (
            <div className="mt-1">{card}</div>
          ) : null}
        </div>
      ) : null}
      {cardInSight ? card : null}
    </article>
  )
}

/** One failure or try: when, and the provider's own words. */
function TroubleEvent({ event }: { event: SystemMessage }) {
  const { technicalDetails: details, failure } = event
  return (
    <p
      data-trouble-event={event.id}
      className="py-1 font-inter text-sm wrap-break-word text-ink-faint"
    >
      <span className="text-ink-ghost">
        {formatReplyClock(event.createdAt)}
      </span>{' '}
      {details?.detail ?? failure?.summary ?? event.content}
      {details?.code ? (
        <span className="ms-1.5 font-mono text-xs text-ink-ghost">
          {details.code}
        </span>
      ) : null}
    </p>
  )
}
