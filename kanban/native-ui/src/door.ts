/** A place in the app that something outside its first page asks for: that page goes there once it is ready. */

import { createSignal, type JsonObject } from '@iii-dev/native-ui'
import { showProject } from './actions'
import { VIEWS, visitView } from './choices'
import { pickMilestone } from './pulse'

const [door, setDoor] = createSignal<JsonObject | null>(null)
export const goTo = (to: JsonObject): void => {
  setDoor(to)
}

/** Goes where it was asked to, if it was. The view is for this visit: the one the person chose is kept. */
export function goThere(): void {
  const to = door()
  if (!to) return
  setDoor(null)
  const project = typeof to.project === 'string' ? to.project : null
  showProject(project)
  const view = VIEWS.find((v) => v.id === to.view)
  if (view) visitView(view.id)
  if (project && typeof to.milestone === 'string') pickMilestone(project, to.milestone)
}
