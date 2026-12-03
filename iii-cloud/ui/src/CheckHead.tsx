// The head of the Check place: its name, the verdict under it and the way on at the end (canvas Ov9), then the pipeline
// as a card of its own.
import { Fragment, type ReactNode } from 'react'
import { type Mark, MarkIcon } from './marks'
import { PlaceTitle } from './parts'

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

/** The way a check ran, as a card (Ov9): done steps ticked and joined in green, the next one an empty ring. Each step opens its detail. */
export function PipeLine({ steps, busy }: { steps: PipeStep[]; busy?: boolean }) {
  return (
    <ol className="iii-cloud-pipe" aria-label="Stages, in the order they run" aria-busy={busy || undefined}>
      {steps.map((st, n) => (
        <Fragment key={st.id}>
          {n > 0 ? (
            <li
              className="iii-cloud-pipe-rule"
              data-done={steps[n - 1].mark === 'ok' || undefined}
              aria-hidden="true"
            />
          ) : null}
          <li>
            <button
              type="button"
              className="iii-cloud-pipe-step"
              data-mark={st.mark}
              aria-pressed={st.on}
              data-linked={st.linked || undefined}
              onClick={st.onPick}
            >
              <MarkIcon mark={st.mark} ring decorative />
              <span className="iii-cloud-pipe-text">
                <span className="iii-cloud-pipe-name">{st.name}</span>
                {st.text ? <span className="iii-cloud-pipe-time">{st.text}</span> : null}
              </span>
              {st.detail ? <span className="iii-cloud-sr">{`: ${st.detail}`}</span> : null}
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
    <>
      <PlaceTitle
        title="Check"
        className="iii-cloud-placetitle iii-cloud-cs-head"
        lineClass="iii-cloud-cs-verdict"
        line={
          <>
            <span>{verdict}</span>
            {chip}
          </>
        }
        below={lines}
      >
        {actions}
      </PlaceTitle>
      {pipe}
    </>
  )
}
