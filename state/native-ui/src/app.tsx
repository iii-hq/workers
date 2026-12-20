/**
 * The state worker's native app for the iii app: the pinned keys as live
 * controls, the scopes and their keys, a scope as a table, one value edited by
 * its types, and every change as it happens. Published by src/native_ui.rs as
 * state/native.js; it needs catalogue 5 (ValueView, Diff, DataGrid, Slider).
 */

import { defineApp } from '@iii-dev/native-ui'
import { KeyPage } from './pages/key'
import { LivePage } from './pages/live'
import { NewPage } from './pages/new'
import { PinsPage } from './pages/pins'
import { RootPage } from './pages/root'
import { ScopePage } from './pages/scope'
import { SearchPage } from './pages/search'
import { widgets } from './widgets'

defineApp({
  catalog: 5,
  pages: {
    root: RootPage,
    live: LivePage,
    scope: ScopePage,
    key: KeyPage,
    search: { component: SearchPage, modal: true },
    new: { component: NewPage, modal: true },
    pins: { component: PinsPage, modal: true },
  },
  widgets,
})
