// The head of the Check place: its name, the verdict under it, the pipeline as one quiet line, and the way on at the end.
import { CircleAlert, CircleCheck, Loader2 } from 'lucide-react'
import { Fragment, type ReactNode } from 'react'
import type { Mark } from './marks'

export type PipeStep = {
  id: string
  name: string
  mark: Mark
  /** Its time, or what it waits for ("1 min 2 s", "waits for you"). */
  text: string
  /** What the step says of itself in words, for a screen reader (its sentence is the detail pane's when it is open). */
  detail?: string
  /** The step shown in the detail pane now, or the one the finding in evidence belongs to. */
  on?: boolean
  linked?: boolean
  onPick: () => void
}

/** What a step shows before its name: a tick (done), a mark for a problem, a spinner (going), an empty ring (next). */
function StepMark({ mark }: { mark: Mark }) {
  if (mark === 'ok') return <CircleCheck className="iii-cloud-pipe-mark" data-mark="ok" aria-hidden />
  if (mark === 'bad') return <CircleAlert className="iii-cloud-pipe-mark" data-mark="bad" aria-hidden />
  if (mark === 'work') return <Loader2 className="iii-cloud-pipe-mark iii-ui-spin" data-mark="work" aria-hidden />
  return <span className="iii-cloud-pipe-ring" aria-hidden />
}

/** The way a check ran, as one quiet line: done steps ticked, the next one an empty ring. Each step opens its detail. */
export function PipeLine({ steps, busy }: { steps: PipeStep[]; busy?: boolean }) {
  return (
    <ol className="iii-cloud-pipe" aria-label="Stages, in the order they run" aria-busy={busy || undefined}>
      {steps.map((st, n) => (
        <Fragment key={st.id}>
          {n > 0 ? <li className="iii-cloud-pipe-rule" aria-hidden="true" /> : null}
          <li>
            <button
              type="button"
              className="iii-cloud-pipe-step"
              data-mark={st.mark}
              aria-pressed={st.on}
              data-linked={st.linked || undefined}
              onClick={st.onPick}
            >
              <StepMark mark={st.mark} />
              <span className="iii-cloud-pipe-name">{st.name}</span>
              {st.text ? <span className="iii-cloud-pipe-time">{st.text}</span> : null}
              {st.detail ? <span className="iii-cloud-pipe-say">{`: ${st.detail}`}</span> : null}
            </button>
          </li>
        </Fragment>
      ))}
    </ol>
  )
}

/** The place's title row: "Check", the verdict (and what else is worth saying under it), and the actions at the end. */
export function CheckHead({
  verdict,
  chip,
  lines,
  pipe,
  actions,
}: {
  verdict: ReactNode
  chip?: ReactNode
  /** Under the verdict: what goes, a pull request, what was not checked, why Deploy waits. */
  lines?: ReactNode
  pipe?: ReactNode
  /** Not on a phone: its bar at the foot has them. */
  actions?: ReactNode
}) {
  return (
    <div className="iii-cloud-ovhead iii-cloud-placetitle iii-cloud-cs-head">
      <div className="iii-cloud-ovhead-text">
        <h2 className="iii-cloud-ovtitle">Check</h2>
        <span className="iii-cloud-ovhead-line iii-cloud-cs-verdict">
          <span>{verdict}</span>
          {chip}
        </span>
        {pipe}
        {lines}
      </div>
      {actions}
    </div>
  )
}
