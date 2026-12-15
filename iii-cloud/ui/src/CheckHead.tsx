// The head of the Check place (canvas b04): eyebrow, the title with the verdict as a pill, a mono line under it and the
// way on at the end; then the pipeline as one strip of cells (iii cloud's plan, the run here, Deploy).
import type { ReactNode } from 'react'
import * as cl from './cloud'
import { type Mark, MarkIcon } from './marks'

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
  /** The step waits for the person (Deploy, ready to go): its ring is the page's blue. */
  you?: boolean
  onPick: () => void
}

/** The way a check ran, as one strip: a cell per step with its state icon, its name and its time. Each cell opens its detail. */
export function PipeLine({ steps, busy }: { steps: PipeStep[]; busy?: boolean }) {
  return (
    <ol className="iii-cloud-pipe" aria-label="Stages, in the order they run" aria-busy={busy || undefined}>
      {steps.map((st) => (
        <li key={st.id}>
          <button
            type="button"
            className="iii-cloud-pipe-step"
            data-mark={st.mark}
            aria-pressed={st.on}
            data-linked={st.linked || undefined}
            data-you={st.you || undefined}
            onClick={st.onPick}
          >
            {st.mark === 'wait' ? (
              <cl.Dot tone={st.you ? 'info' : 'idle'} />
            ) : (
              <MarkIcon mark={st.mark} ring decorative />
            )}
            <span className="iii-cloud-pipe-text">
              <span className="iii-cloud-pipe-name">{st.name}</span>
              {st.text ? <span className="iii-cloud-pipe-time">{st.text}</span> : null}
            </span>
            {st.detail ? <span className="iii-cloud-sr">{`: ${st.detail}`}</span> : null}
          </button>
        </li>
      ))}
    </ol>
  )
}

/** The place's head: "Check" with the verdict pill, the verdict sentence (and what else is worth saying under it), and the actions. */
export function CheckHead({
  eyebrow,
  verdict,
  pill,
  lines,
  pipe,
  actions,
}: {
  /** "project · environment". */
  eyebrow?: ReactNode
  /** The verdict in a sentence, under the title. */
  verdict: ReactNode
  /** The verdict in a word, beside the title (a `cl.StatePill`). */
  pill?: ReactNode
  /** Under the verdict: what goes, a pull request, what was not checked, why Deploy waits. */
  lines?: ReactNode
  pipe?: ReactNode
  actions?: ReactNode
}) {
  return (
    <>
      <cl.PageHead
        eyebrow={eyebrow}
        title="Check"
        pill={pill}
        sub={
          <>
            <span className="iii-cloud-cs-verdict">
              <span>{verdict}</span>
            </span>
            {lines}
          </>
        }
        actions={actions}
      />
      {pipe}
    </>
  )
}
