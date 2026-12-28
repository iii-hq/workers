/** Where a widget on Home leads: the app at a project and a view, with a milestone picked, or a line when it is gone. */

import { batch, createEffect, createSignal, type JsonObject } from '@iii-dev/native-ui'
import { showProject } from './actions'
import { setView, VIEWS, type View, view } from './choices'
import { arrived, missing, pickMilestone, readsBegun, subject, watching } from './pulse'
import { filters } from './state'

const text = (value: unknown) => (typeof value === 'string' && value ? value : null)

/** The milestone looked for, until the worker says whether it is there: in an answer asked for after `since`. */
const [sought, setSought] = createSignal<{ project: string; milestone: string; since: number } | null>(null)
/** What was asked for and isn't there any more, and the view that says so. */
const [lost, setLost] = createSignal<{ what: 'project' | 'milestone'; view: View } | null>(null)

export { lost }
export const forgetLost = () => setLost(null)

/** Goes where the widget says, as if the person had chosen it there. Without params the app opens as it was. */
export function goThere(to: JsonObject): void {
  const chosen = VIEWS.find((v) => v.id === to.view)
  if (!chosen) return
  const [project, milestone] = [text(to.project), text(to.milestone)]
  batch(() => {
    setLost(null)
    setSought(project && milestone ? { project, milestone, since: readsBegun() } : null)
    showProject(project)
    setView(chosen.id)
    if (project && milestone) pickMilestone(project, milestone)
  })
}

/** What is gone: every project instead of an empty page, and a line that says it. */
export function followDoor(): void {
  const instead = (what: 'project' | 'milestone') =>
    batch(() => {
      setSought(null)
      showProject(null)
      setLost({ what, view: view() })
    })
  createEffect(() => watching() && !!subject() && missing() && instead('project'))
  createEffect(() => {
    const [at, answer] = [sought(), arrived()]
    if (!at || answer?.key !== at.project || answer.turn <= at.since) return
    const there = answer.read.projects.some((p) => p.milestones.some((m) => m.id === at.milestone))
    if (there || subject() !== at.project) setSought(null)
    else instead('milestone')
  })
  // Said until the person goes on.
  createEffect(() => {
    const now = lost()
    if (now && (filters().projects.length || view() !== now.view)) setLost(null)
  })
}
