/**
 * Where a widget leads: the app at a project and a view, with a milestone picked. A page of its own only because an
 * app opens its first page as it was, whatever the widget says: this one tells it where to be, and leaves.
 */

import { type JsonObject, onCleanup, onMount, Page, usePage } from '@iii-dev/native-ui'
import { goTo } from '../door'

export function AtPage(props: { params: JsonObject }) {
  const page = usePage()
  onMount(() => {
    goTo(props.params)
    page.pop()
    // With nothing under it to go back to, it becomes the first page itself.
    const stuck = setTimeout(() => page.replace('root'), 1_000)
    onCleanup(() => clearTimeout(stuck))
  })
  return <Page testTag="at" title="Kanban" />
}
