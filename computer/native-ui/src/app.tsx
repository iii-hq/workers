/**
 * The computer worker's native app for the iii app: the open desktops on a
 * wall, each one live, what was done on it, and taking control from the
 * phone. Published by src/native_ui.rs as computer/native.js.
 */

import { defineApp } from '@iii-dev/native-ui'
import { ControlPage } from './pages/control'
import { HistoryPage } from './pages/history'
import { KeysPage } from './pages/keys'
import { OpenPage } from './pages/open'
import { RootPage } from './pages/root'
import { TaskPage } from './pages/task'

defineApp({
  catalog: 3,
  pages: {
    root: RootPage,
    control: { component: ControlPage, fullScreen: true },
    history: HistoryPage,
    open: { component: OpenPage, modal: true },
    keys: { component: KeysPage, modal: true },
    task: TaskPage,
  },
})
