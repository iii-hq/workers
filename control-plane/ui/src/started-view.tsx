/**
 * Just started (review 2.5): on top of the first screen until the person opens it or puts it away. While it runs, the
 * agent's last sentence; when it ends, the first line of its answer. And the answer itself, first in the detail of an
 * agent that finished.
 */

import { Button, IconButton, Markdown, Skeleton } from '@iii-dev/console-ui'
import { useState } from 'react'
import { Bot, Check, CircleStop, Clock, MessageSquare, TriangleAlert, User, Wallet, X } from '@iii-workers/icons'
import { money } from './company'
import type { QueueEntry } from './model'
import { type NeedsHandlers, NeedsYouRow } from './needsyou'
import { useMinute } from './schedules'
import { isOver, lasted, type Started, startedFacts, type StartedMood, startedMood } from './started'
import type { ActivityResult, ActivitySummary } from './types'

/** What the row says when the agent has said nothing. */
const QUIET: Record<StartedMood, string> = { running: '', waits: 'Waits for you', done: 'Finished', failed: 'It failed', stopped: 'It was stopped' }

export interface JustStartedProps {
  started: Started
  /** What each one is stopped at: its row asks it and takes the answer. */
  asks: ReadonlyMap<string, QueueEntry>
  handlers: NeedsHandlers
  selectedId: string | null
  onOpenChat: (sessionId: string) => void
  phone: boolean
}

export function JustStarted({ started, asks, handlers, selectedId, onOpenChat, phone }: JustStartedProps) {
  const now = useMinute()
  // The machine closes the item before it answers: its row stays until it has said what happened.
  const [acting, setActing] = useState<ReadonlyMap<string, QueueEntry>>(new Map())
  const hold = (id: string, entry: QueueEntry | null) =>
    setActing((held) => {
      const next = new Map(held)
      if (entry) next.set(id, entry)
      else next.delete(id)
      return next
    })
  if (started.items.length === 0) return null
  return (
    <section className={`cp-js ${phone ? 'is-phone' : ''}`} aria-label="Just started">
      <div className="cp-js-h">Just started</div>
      <div role="list">
        {started.items.map((work) => {
          const mood = startedMood(work)
          const over = isOver(mood)
          const facts = startedFacts(work, now)
          const Icon = { running: Bot, waits: Bot, done: Check, failed: TriangleAlert, stopped: CircleStop }[mood]
          const chat = () => {
            started.leave(work.activity_id)
            onOpenChat(work.external_id)
          }
          const aside = (
            <>
              <IconButton label={`Open the chat of ${work.name}`} size="sm" variant="ghost" onClick={chat}>
                <MessageSquare size={16} />
              </IconButton>
              <IconButton label="Dismiss" size="sm" variant="ghost" onClick={() => started.leave(work.activity_id)}>
                <X size={16} />
              </IconButton>
            </>
          )
          const ask = acting.get(work.activity_id) ?? asks.get(work.activity_id)
          if (ask) return <NeedsYouRow key={ask.item.id} entry={ask} handlers={handlers} narrow={phone} now={now} step={null} aside={aside} onActing={(state) => hold(work.activity_id, state === 'started' ? ask : null)} />
          const dots = mood === 'running' && (
            <span className="cp-js-dots" role="img" aria-label="Running">
              <i />
              <i />
              <i />
            </span>
          )
          return (
            <div key={work.activity_id} role="listitem" className={`cp-js-r is-${mood} ${selectedId === work.activity_id ? 'is-open' : ''}`}>
              <span className="cp-js-i" aria-hidden="true">
                <Icon size={16} />
              </span>
              <button type="button" className="cp-js-x" onClick={() => handlers.onInspect(work.activity_id)}>
                <span className="cp-js-n">
                  <b className="cp-ui-trunc">{work.name}</b>
                  {phone && facts.length > 0 && <span className="cp-ui-faint">{facts.join(' · ')}</span>}
                  {dots}
                </span>
                <span className={`cp-ui-trunc ${over ? '' : 'cp-ui-faint'}`} role={over ? 'status' : undefined}>
                  {work.line || QUIET[mood]}
                </span>
              </button>
              {!phone && facts.map((fact) => <span key={fact} className="cp-js-f">{fact}</span>)}
              {phone ? (
                <Button size="lg" variant="secondary" className="cp-wk-sq" aria-label="Open chat" onClick={chat}>
                  <MessageSquare size={16} />
                </Button>
              ) : (
                <>
                  <Button size="sm" variant="secondary" onClick={chat}>
                    <MessageSquare size={16} />
                    Open chat
                  </Button>
                  <IconButton label="Dismiss" size="sm" variant="ghost" onClick={() => started.leave(work.activity_id)}>
                    <X size={16} />
                  </IconButton>
                </>
              )}
            </div>
          )
        })}
      </div>
    </section>
  )
}

export function FinalAnswer({ result, by, deployedAs }: { result: ActivityResult | null; by: string | null; deployedAs?: ActivitySummary['deployed_as'] }) {
  if (!result) return <Skeleton className="cp-ui-sk cp-ans-sk" />
  return (
    <>
      {/* An answer of before the deploy may still ask for it. */}
      {deployedAs && result.at != null && result.at < deployedAs.at && <p className="cp-ui-meta">{`After this answer, it went in deployment #${deployedAs.number}.`}</p>}
      {result.text ? (
        <div className="cp-ans">
          <Markdown>{result.text}</Markdown>
        </div>
      ) : (
        <p className="cp-ui-meta">It ended without an answer.</p>
      )}
      <ul className="cp-kv" aria-label="What it took">
        {result.took_ms != null && (
          <li>
            <Clock size={16} />
            {lasted(result.took_ms)}
          </li>
        )}
        {result.cost_usd != null && (
          <li>
            <Wallet size={16} />
            {money(result.cost_usd)}
          </li>
        )}
        {by && (
          <li>
            <User size={16} />
            {by}
          </li>
        )}
      </ul>
    </>
  )
}
