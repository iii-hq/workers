/**
 * The bars over the live view while a person is needed (`browser::handoff`).
 * The tab on show says what is asked, with the one button that answers it;
 * another tab that waits says so, with the way there. They sit above the
 * page, so they cover none of the site's own buttons.
 */

import { Button, type Host, StatusPanel } from '@iii-dev/console-ui'
import { type ReactNode, useCallback, useEffect, useState } from 'react'
import { type BrowserHandoff, confirmBrowserHandoff } from '../lib/browser'
import { handoffKey } from '../lib/handoffs'

/** After the button: how long the bar says it was heard while whoever asked
 * goes on, asks for something else, or closes the tab. */
export const HEARD_MS = 20_000
/** One request ended and the next is on its way: the bar holds its place. */
export const SWAP_MS = 1_000
/** A request that takes the place of another cannot be answered by the
 * second half of a double click. */
export const UNREAD_MS = 600

/** The requests answered here: on the way, taken by the worker, or too late. */
export type Answers = Readonly<Record<string, 'sent' | 'heard' | 'late'>>

export interface HandoffBarState {
  handoff: BrowserHandoff
  /** False once it is answered or over: the button is off. */
  waiting: boolean
  /** The answer given here is on its way. */
  sent: boolean
  /** The worker took the answer given here. */
  heard: boolean
  /** Requests queued behind this one. */
  more: number
}

/** What the bar shows: the oldest request nobody answered here yet, else the
 * last one it showed, until that is let go. */
export function handoffBar(
  handoffs: readonly BrowserHandoff[],
  answers: Answers,
  last: BrowserHandoff | null,
): HandoffBarState | null {
  const open = handoffs.filter((h) => !answers[handoffKey(h)])
  if (open.length > 0) {
    return { handoff: open[0], waiting: true, sent: false, heard: false, more: open.length - 1 }
  }
  if (!last) return null
  const answer = answers[handoffKey(last)]
  return { handoff: last, waiting: false, sent: answer === 'sent', heard: answer === 'heard', more: 0 }
}

export function HandoffBar({
  host,
  sessionId,
  handoffs,
  heldBy,
  children,
}: {
  host: Host
  sessionId: string
  handoffs: readonly BrowserHandoff[]
  heldBy?: string
  children?: ReactNode
}) {
  const [answers, setAnswers] = useState<Answers>({})
  const [last, setLast] = useState<BrowserHandoff | null>(null)
  // A current holder takes the place of the receipt once the request is over.
  const replaced = Boolean(children) && handoffs.length === 0
  const bar = handoffBar(handoffs, answers, last)
  const handoff = bar?.handoff
  const key = handoff ? handoffKey(handoff) : null
  const waiting = bar?.waiting === true
  const sent = bar?.sent === true
  const heard = bar?.heard === true
  // The request whose words have been up long enough to be answered.
  const [readable, setReadable] = useState(key)

  // biome-ignore lint/correctness/useExhaustiveDependencies: the key stands in for the request
  useEffect(() => {
    if (!handoff) return
    if (replaced) {
      setLast(null)
      return
    }
    if (waiting) {
      setLast(handoff)
      const timer = window.setTimeout(() => setReadable(key), UNREAD_MS)
      return () => window.clearTimeout(timer)
    }
    // However long the answer takes, the bar stays until it is known.
    if (sent) return
    const timer = window.setTimeout(() => setLast(null), heard ? HEARD_MS : SWAP_MS)
    return () => window.clearTimeout(timer)
  }, [key, waiting, sent, heard, replaced])

  const confirm = useCallback(() => {
    if (!handoff || !key) return
    setAnswers((all) => ({ ...all, [key]: 'sent' }))
    confirmBrowserHandoff(host.iii, sessionId, handoff.handoff_id).then(
      // Not taken: it was over already, and the bar goes with it.
      (taken) => setAnswers((all) => ({ ...all, [key]: taken ? 'heard' : 'late' })),
      // Not delivered: the button comes back.
      () => setAnswers(({ [key]: _, ...others }) => others),
    )
  }, [host, sessionId, handoff, key])

  if (!bar || replaced) return children ?? null
  const headline = bar.heard ? 'Got it' : 'Waiting for you'
  return (
    <div className="br-ui-banner br-ui-handoff" role="alert">
      <StatusPanel
        variant="warn"
        headline={heldBy && !bar.heard ? `${headline} · ${heldBy}` : headline}
        detail={
          bar.heard
            ? heldBy || 'iii goes on from here. If anything is left to do, it says so here.'
            : `${bar.handoff.instructions}${bar.more > 0 ? ` (${bar.more} more waiting)` : ''}`
        }
      />
      <Button
        variant="primary"
        size="sm"
        onClick={confirm}
        disabled={!bar.waiting || readable !== key}
      >
        {bar.handoff.confirm_label}
      </Button>
    </div>
  )
}

/** Another tab waits for the person: the way there. */
export function OtherTabBar({ label, onShow }: { label: string; onShow: () => void }) {
  return (
    <div className="br-ui-banner br-ui-handoff" role="alert">
      <StatusPanel variant="warn" headline="Another tab is waiting for you" detail={label} />
      <Button variant="primary" size="sm" onClick={onShow}>
        Show it
      </Button>
    </div>
  )
}
