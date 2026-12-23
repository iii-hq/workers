/** All the canvases of a project, or the ones put away. */

import { createEffect, createMemo, createSignal, EmptyState, type JsonObject, Page, Show } from '@iii-dev/native-ui'
import { canvasMenu, open } from '../actions'
import { type Listing, readListing } from '../model/api'
import { NO_PROJECT } from '../model/library'
import { canvases, why } from '../model/words'
import { CanvasList, useCanvasRows } from '../rows'
import { FN, listing, load, loadError, read, useListing } from '../store'
import { Waiting } from '../ui'

export function ShelfPage(props: { params: JsonObject }) {
  const away = props.params.away === true
  const project = typeof props.params.project === 'string' ? props.params.project : null
  const tag = typeof props.params.tag === 'string' ? props.params.tag : null
  useListing()
  const [put, setPut] = createSignal<Listing | null>(null)
  const [error, setError] = createSignal('')
  const again = () =>
    read(FN.list, { archived: true, limit: 200 }).then(
      (answer) => {
        setPut(readListing(answer))
        setError('')
      },
      (e) => setError(why(e)),
    )
  // The library says how many are put away each time one goes or comes back.
  if (away) {
    createEffect(() => {
      listing()
      void again()
    })
  }
  const from = () => (away ? put() : listing())
  const mine = createMemo(() =>
    (from()?.canvases ?? []).filter((c) => (away || c.project === project) && (tag === null || c.tags.includes(tag))),
  )
  const rows = useCanvasRows(() => [{ key: 'all', name: '', hue: 'none', canvases: mine() }])
  const title = away ? 'Put away' : (project ?? NO_PROJECT)
  return (
    <Page title={title} subtitle={`${canvases(mine().length)}${tag === null ? '' : ` with the tag ${tag}`}`}>
      <Show
        when={from()}
        fallback={
          <Waiting
            what="the canvases"
            error={away ? error() : loadError()}
            retry={() => void (away ? again() : load())}
          />
        }
      >
        <CanvasList
          testTag="canvases"
          source={rows}
          onPick={(id) => open(id)}
          onMenu={(id) => {
            const c = mine().find((one) => one.id === id)
            if (c) void canvasMenu(c, c.count, null)
          }}
          onRefresh={() => void (away ? again() : load())}
          empty={
            <EmptyState
              testTag="none"
              icon={away ? 'archive' : 'layout-dashboard'}
              title={away ? 'Nothing is put away' : 'No canvas here any more'}
            />
          }
        />
      </Show>
    </Page>
  )
}
