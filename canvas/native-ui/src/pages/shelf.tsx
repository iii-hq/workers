/** All the canvases of a project, or the ones put away. */

import {
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  type JsonObject,
  onCleanup,
  Page,
  Show,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import { canvasMenu, open } from '../actions'
import type { Listing } from '../model/api'
import { NO_PROJECT } from '../model/library'
import { canvases, count, why } from '../model/words'
import { CanvasList, useCanvasRows } from '../rows'
import { listing, load, loadError, readWhole, useListing } from '../store'
import { Notices, Waiting } from '../ui'

export function ShelfPage(props: { params: JsonObject }) {
  const away = props.params.away === true
  const project = typeof props.params.project === 'string' ? props.params.project : null
  const tag = typeof props.params.tag === 'string' ? props.params.tag : null
  useListing()
  const [put, setPut] = createSignal<Listing | null>(null)
  const [error, setError] = createSignal('')
  /** Read on its own: what is put away, and a project of a library too large to be here whole. */
  const own = () => away || (project !== null && !!listing()?.cursor)
  let generation = 0
  const again = async () => {
    const mine = ++generation
    try {
      const all = await readWhole(away ? { archived: true } : { project: project ?? '' })
      if (mine !== generation) return
      setPut(all)
      setError('')
    } catch (e) {
      if (mine === generation) setError(why(e))
    }
  }
  onCleanup(() => generation++)
  // The library says when one goes or comes back.
  createEffect(() => {
    listing()
    if (own()) void untrack(again)
  })
  const from = () => (own() ? put() : listing())
  const wrong = () => (own() ? error() : loadError())
  const readAgain = () => (own() ? again() : load())
  const retry = () => void readAgain()
  const mine = createMemo(() =>
    (from()?.canvases ?? []).filter((c) => (away || c.project === project) && (tag === null || c.tags.includes(tag))),
  )
  /** More than are read of it. */
  const rest = () => (own() && from()?.cursor ? (from()?.total ?? 0) - mine().length : 0)
  const rows = useCanvasRows(() => [{ key: 'all', name: '', hue: 'none', canvases: mine(), count: mine().length }])
  const title = away ? 'Put away' : (project ?? NO_PROJECT)
  return (
    <Page title={title} subtitle={`${canvases(mine().length)}${tag === null ? '' : ` with the tag ${tag}`}`}>
      <Show when={from()} fallback={<Waiting what="the canvases" error={wrong()} retry={retry} />}>
        <Notices stale={wrong()} disk={from()?.diskTrouble} retry={retry} />
        <CanvasList
          testTag="canvases"
          source={rows}
          onPick={(id) => open(id)}
          onMenu={(id) => {
            const c = mine().find((one) => one.id === id)
            if (c) void canvasMenu(c, c.count, null)
          }}
          again={readAgain}
          footer={
            <Text role="small" tone="muted" padding={[10, 16]} visible={rest() > 0} testTag="rest">
              {`${count(rest(), 'older canvas', 'older canvases')} not shown here. Look for words on their screens.`}
            </Text>
          }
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
