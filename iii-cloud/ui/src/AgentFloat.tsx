// Your agent while it does the check for you: a window that floats over the lower right of the page (the page stays
// whole and usable under it), with its steps, the one going on, what it did last, Stop, and a way to talk to it. Made
// small, it is a pill. What it says comes from agentView; this only draws it.
import { Button, Checkbox, IconButton } from '@iii-dev/console-ui'
import { Bot, Maximize2, Minus } from 'lucide-react'
import { createContext, type ReactNode, useContext } from 'react'
import type { AgentPhase, AgentStep } from './agentView'
import { MarkIcon } from './marks'
import { type StepItem, StepList } from './parts'

/** The pill's words: the step going on, and how long it has been at it. */
export const pillWords = (steps: AgentStep[], phase: AgentPhase, since: string) =>
  `${phase === 'asks' ? 'Waits for your answer' : (steps.find((x) => x.state === 'now')?.label.split(':')[0] ?? 'Your agent')} · ${since}`

/** A step as the float draws it: done (a ticked ring), going on (a ring that turns), or next (an empty ring). */
const stepOf = (st: AgentStep): StepItem => ({
  key: st.key,
  lead: <MarkIcon mark={st.state === 'done' ? 'ok' : st.state === 'now' ? 'work' : 'wait'} size="sm" ring decorative />,
  title: st.label,
  detail: st.detail,
  state: st.state,
})

/** The pill's words: the step in ink at 500, the time after it in ink-faint (the words end with " · <time>"). */
function PillWords({ words }: { words: string }) {
  const at = words.lastIndexOf(' · ')
  if (at < 0) return <span>{words}</span>
  return (
    <span>
      <span className="iii-cloud-float-step">{words.slice(0, at)}</span>
      <span className="iii-cloud-float-since">{words.slice(at)}</span>
    </span>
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
          <PillWords words={pill} />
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
              <IconButton label="Open the chat" variant="ghost" onClick={onChat}>
                <Maximize2 />
              </IconButton>
            ) : null}
            <IconButton label="Make it small" variant="ghost" onClick={() => onSmall(true)}>
              <Minus />
            </IconButton>
          </header>
          <StepList label="Its steps" steps={steps.map(stepOf)} />
          {last ? (
            <div className="iii-cloud-float-last">
              <span className="iii-cloud-desc">Last</span>
              <span className="iii-cloud-mono">{last}</span>
            </div>
          ) : null}
          {askFirst == null ? null : (
            <Checkbox
              className="iii-cloud-float-ask"
              title="Chosen when you pressed Do it for me"
              label="Ask me before it deploys"
              checked={askFirst}
              disabled
              readOnly
            />
          )}
          <footer className="iii-cloud-float-foot">{acts}</footer>
        </section>
      )}
    </div>
  )
}

/** Whether the window is a pill: the page shell holds it, so every "Your agent is on it" shows or hides the one window. */
export const FloatState = createContext<{ small: boolean; onSmall: (small: boolean) => void }>({
  small: false,
  onSmall: () => undefined,
})

/** "Your agent is on it", where a button would start the agent: it shows or hides the window. */
export function OnItButton() {
  const { small, onSmall } = useContext(FloatState)
  return (
    <Button variant="secondary" className="iii-cloud-onit" aria-pressed={!small} onClick={() => onSmall(!small)}>
      <MarkIcon mark="work" size="sm" decorative />
      Your agent is on it
    </Button>
  )
}
