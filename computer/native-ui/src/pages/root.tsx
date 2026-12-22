/**
 * "Computer": the wall of open desktops and, beside it or over it, the one
 * being looked at. The host arranges the two (one card on a phone, two
 * columns on an unfolded Duo, a tablet or a Mac).
 */

import {
  Button,
  createEffect,
  createMemo,
  EmptyState,
  For,
  IconButton,
  iii,
  ListDetail,
  on,
  onCleanup,
  onMount,
  Page,
  Show,
  Spinner,
  StatusPanel,
} from '@iii-dev/native-ui'
import { type ActDone, type ControlChanged, computer, EVENT, type FrameChange, forSession, listen } from '../api'
import { loadKeys } from '../keys'
import { desktops, feedOf, listError, loaded, refresh, select, selected } from '../state'
import { ComputerPage } from './computer'
import { mainDesktop, Wall } from './wall'

/** How often the wall reads a desktop's picture: the big one, and the others. */
const MAIN_MS = 1000
const OTHER_MS = 4000

const viewer = `wall-${Math.random().toString(36).slice(2, 10)}`

/** Follows one desktop while the app is on screen: its actions, its picture and what changed. */
function Watcher(props: { id: string }) {
  const id = props.id
  const feed = feedOf(id)
  createEffect(() => {
    if (!iii.env.visible || !iii.env.online) return
    if (desktops().find((d) => d.id === id)?.coordinates.supported === false) return
    let on = true
    const every = () => (selected() === id || mainDesktop()?.id === id ? MAIN_MS : OTHER_MS)
    const offs = [
      listen<ActDone>(EVENT.act, forSession(id), (done) => feed.acted(done)),
      listen<FrameChange>(EVENT.frame, { args: { session_id: id } }, (c) => feed.changed(c, every())),
    ]
    void Promise.all(offs.map((off) => off.ready)).then(async (ready) => {
      if (!on || !ready[1]) return
      try {
        await computer.watch(id, viewer)
        if (!on) return
        feed.setLive(true)
        feed.readSoon(0)
      } catch {
        // No picture of this one; its card says so.
      }
    })
    onCleanup(() => {
      on = false
      for (const off of offs) off()
      feed.stop()
      computer.unwatch(id, viewer).catch(() => {})
    })
  })
  return null
}

export function RootPage() {
  const online = () => iii.env.online
  const ids = createMemo(() => desktops().map((d) => d.id), [], {
    equals: (a, b) => a.length === b.length && a.every((id, i) => id === b[i]),
  })

  onMount(() => void loadKeys())

  // Opened, closed or taken: read the list again.
  createEffect(() => {
    if (!iii.env.visible || !online()) return
    const offs = [
      listen(EVENT.sessionStarted, {}, () => void refresh()),
      listen(EVENT.sessionStopped, {}, () => void refresh()),
      listen<ControlChanged>(EVENT.control, {}, () => void refresh()),
    ]
    let bound = true
    void Promise.all(offs.map((off) => off.ready)).then(() => {
      if (bound) void refresh()
    })
    onCleanup(() => {
      bound = false
      for (const off of offs) off()
    })
  })

  // Two columns never leave the second one empty.
  createEffect(
    on(
      () => iii.env.windowClass === 'wide' && selected() === null && mainDesktop()?.id,
      (first) => {
        if (first) select(first)
      },
    ),
  )

  const open = () => void iii.nav.push('open')
  const subtitle = () => {
    const n = desktops().length
    return n === 0 ? null : `${n} open`
  }

  return (
    <Page
      testTag="computer"
      title="Computer"
      subtitle={subtitle()}
      actions={<IconButton testTag="open" icon="plus" label="Open a computer" enabled={online()} onPress={open} />}
      top={
        <Show when={listError()}>
          <StatusPanel
            testTag="list-error"
            variant="alert"
            headline="Couldn't read the computers"
            detail={listError()}
            action={
              <Button testTag="list-retry" small enabled={online()} onPress={() => void refresh()}>
                Retry
              </Button>
            }
          />
        </Show>
      }
    >
      <For each={ids()}>{(id) => <Watcher id={id} />}</For>
      <Show
        when={desktops().length > 0}
        fallback={
          <Show when={loaded()} fallback={<Spinner testTag="loading" padding={32} />}>
            <EmptyState
              testTag="none-open"
              icon="monitor"
              title="No computer is open"
              description="Open one to watch an agent use it, or to use it yourself from here."
              actions={
                <Button testTag="empty-open" kind="primary" icon="plus" enabled={online()} onPress={open}>
                  Open a computer
                </Button>
              }
            />
          </Show>
        }
      >
        <ListDetail
          testTag="split"
          listTitle="Computers"
          detailFullHeight
          showDetail={selected() !== null}
          onDismiss={() => select(null)}
          list={<Wall />}
          detail={
            <Show when={selected()} keyed>
              {(id: string) => <ComputerPage id={id} />}
            </Show>
          }
          emptyDetail={<EmptyState icon="monitor" title="Pick a computer" />}
        />
      </Show>
    </Page>
  )
}
