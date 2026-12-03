// Your agent while it does the check for you: a window that floats over the lower right of the page (the page stays
// whole and usable under it), with its steps, the one going on, what it did last, Stop, and a way to talk to it. Made
// small, it is a pill. What it says comes from agentView; this only draws it.
import { Button } from '@iii-dev/console-ui'
import { Bot, CircleCheck, Maximize2, Minus } from 'lucide-react'
import type { ReactNode } from 'react'
import type { AgentPhase, AgentStep } from './agentView'

/** The pill's words: the step going on, and how long it has been at it. */
export const pillWords = (steps: AgentStep[], phase: AgentPhase, since: string) =>
  `${phase === 'asks' ? 'Waits for your answer' : (steps.find((x) => x.state === 'now')?.label.split(':')[0] ?? 'Your agent')} · ${since}`

/** One step: done (ticked), going on (a ring that turns), or next (an empty ring). */
function Step({ step }: { step: AgentStep }) {
  return (
    <li
      className="iii-cloud-float-step"
      data-state={step.state}
      aria-current={step.state === 'now' ? 'step' : undefined}
    >
      {step.state === 'done' ? (
        <CircleCheck className="iii-cloud-float-mark" data-state="done" aria-hidden />
      ) : (
        <span
          className={step.state === 'now' ? 'iii-cloud-float-mark iii-ui-spin' : 'iii-cloud-float-mark'}
          aria-hidden
        />
      )}
      <span className="iii-cloud-float-text">
        <span>{step.label}</span>
        {step.detail ? <span className="iii-cloud-desc">{step.detail}</span> : null}
      </span>
    </li>
  )
}

export function AgentFloat({
  small,
  onSmall,
  title,
  sub,
  steps,
  last,
  askFirst,
  acts,
  pill,
  onChat,
  label,
}: {
  small: boolean
  onSmall: (small: boolean) => void
  title: string
  sub: ReactNode
  steps: AgentStep[]
  /** What it did last ("edited worker-compose.yaml · +3 −1"). */
  last?: string | null
  /** Whether it asks before it deploys: said, not changed here (it was chosen with "Do it for me"). */
  askFirst?: boolean | null
  /** Stop, and the way into its chat. */
  acts: ReactNode
  pill: string
  /** The header's way into the chat; absent when there is no chat to open. */
  onChat?: () => void
  /** What the window is called for a screen reader. */
  label: string
}) {
  return (
    <div className="iii-cloud-float-slot">
      {small ? (
        <button
          type="button"
          className="iii-cloud-float-pill"
          aria-label={`Show your agent: ${pill}`}
          onClick={() => onSmall(false)}
        >
          <span className="iii-cloud-float-bot">
            <Bot aria-hidden />
          </span>
          {pill}
        </button>
      ) : (
        <section className="iii-cloud-float" aria-label={label}>
          <header className="iii-cloud-float-head">
            <span className="iii-cloud-float-bot">
              <Bot aria-hidden />
            </span>
            <span className="iii-cloud-float-title">
              <b>{title}</b>
              <span className="iii-cloud-desc">{sub}</span>
            </span>
            {onChat ? (
              <button type="button" className="iii-cloud-float-btn" aria-label="Open the chat" onClick={onChat}>
                <Maximize2 aria-hidden />
              </button>
            ) : null}
            <button
              type="button"
              className="iii-cloud-float-btn"
              aria-label="Make it small"
              onClick={() => onSmall(true)}
            >
              <Minus aria-hidden />
            </button>
          </header>
          <ol className="iii-cloud-float-steps" aria-label="Its steps">
            {steps.map((st) => (
              <Step key={st.key} step={st} />
            ))}
          </ol>
          {last ? (
            <div className="iii-cloud-float-last">
              <span className="iii-cloud-desc">Last</span>
              <span className="iii-cloud-mono">{last}</span>
            </div>
          ) : null}
          {askFirst == null ? null : (
            <label className="iii-cloud-float-ask" title="Chosen when you pressed Do it for me">
              <input type="checkbox" checked={askFirst} disabled readOnly />
              Ask me before it deploys
            </label>
          )}
          <footer className="iii-cloud-float-foot">{acts}</footer>
        </section>
      )}
    </div>
  )
}

/** "Your agent is on it", where "Do it for me" was: it shows or hides the window. */
export function OnItButton({ small, onSmall }: { small: boolean; onSmall: (small: boolean) => void }) {
  return (
    <Button variant="secondary" className="iii-cloud-onit" aria-pressed={!small} onClick={() => onSmall(!small)}>
      <span className="iii-cloud-float-ring iii-ui-spin" aria-hidden />
      Your agent is on it
    </Button>
  )
}
