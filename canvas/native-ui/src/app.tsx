/**
 * The canvas worker's screens in the iii app: the library of what agents
 * drew, a canvas with its screens on one surface, the notes a person writes
 * on them and what came of each round, and four widgets for Home. Published by src/native_ui.rs as
 * canvas/native.js; it needs catalogue 7 (Canvas, Compare, Blocks, Pin).
 *
 * No picture and no page goes through this script: it hands the host the
 * worker's own references to them (src/model/api.ts).
 */

import { defineApp } from '@iii-dev/native-ui'
import { AgentPage } from './pages/agent'
import { CanvasPage } from './pages/canvas'
import { RootPage } from './pages/library'
import { PlayPage } from './pages/play'
import { RoundPage } from './pages/round'
import { RoundsPage } from './pages/rounds'
import { SearchPage } from './pages/search'
import { ShelfPage } from './pages/shelf'
import { screen } from './ui'
import { canvases, current, kept, look } from './widgets'

defineApp({
  catalog: 7,
  pages: {
    root: screen(RootPage),
    search: screen(SearchPage),
    shelf: screen(ShelfPage),
    canvas: screen(CanvasPage),
    play: { component: screen(PlayPage), fullScreen: true },
    rounds: screen(RoundsPage),
    round: screen(RoundPage),
    agent: screen(AgentPage),
  },
  widgets: { current, canvases, look, kept },
})
