/**
 * The computer worker's native app for the iii app: the wall of screens, one
 * computer live, the wheel, what was done on each with the screen before and
 * after, a task that asks, and the widgets. Published by src/native_ui.rs as
 * computer/native.js; it needs catalogue 6 (pictures as files, with a region
 * and a pointer).
 *
 * No picture passes through the script: the host fetches them, and the live
 * screen, straight from the worker.
 */
import { defineApp, Show } from '@iii-dev/native-ui'
import { AddPage } from './pages/add'
import { DayPage } from './pages/day'
import { DeskPage } from './pages/desk'
import { DidPage } from './pages/did'
import { KeysPage } from './pages/keys'
import { LivePage } from './pages/live'
import { NowPage } from './pages/now'
import { SidewaysPage } from './pages/sideways'
import { TaskPage } from './pages/task'
import { WallPage } from './pages/wall'
import { WheelPage } from './pages/wheel'
import { isWide, screen } from './ui'
import { did, minutes, needs, one, screens } from './widgets'

defineApp({
  catalog: 6,
  pages: {
    root: screen(() => (
      <Show when={isWide()} fallback={<WallPage />}>
        <DeskPage />
      </Show>
    )),
    live: screen(LivePage),
    wheel: screen(WheelPage),
    sideways: { component: screen(SidewaysPage), fullScreen: true },
    did: screen((props) => (
      <Show when={isWide()} fallback={<DidPage params={props.params} />}>
        <DayPage params={props.params} />
      </Show>
    )),
    task: screen(TaskPage),
    add: screen(AddPage),
    now: screen(NowPage),
    keys: screen(KeysPage),
  },
  widgets: { one, needs, did, screens, minutes },
})
