/**
 * The memory worker's native app for the iii app: what it knows as a book,
 * what it learnt this week, what is worth a look, what a chat would be told,
 * one memory and a new one. Published by src/native_ui.rs as
 * memory/native.js; it needs catalogue 6 (Diff in words, the opposed bars,
 * a snapping Scroll, iii.chat).
 *
 * The worker decides what a chat is told and does every sum that needs a
 * timezone; the script says it in a person's words (src/model).
 */

import { defineApp } from '@iii-dev/native-ui'
import { AskPage } from './pages/ask'

import { EndingPage } from './pages/ending'
import { FindPage } from './pages/find'
import { MemoryPage } from './pages/memory'
import { NewPage } from './pages/new'
import { RootPage } from './pages/root'
import { TidyPage } from './pages/tidy'
import { WeekPage } from './pages/week'
import { screen } from './ui'
import { ask, latest, made, next, still, today, week, you } from './widgets'

defineApp({
  catalog: 6,
  pages: {
    root: screen(RootPage),
    week: WeekPage,
    tidy: TidyPage,
    ending: screen(EndingPage),
    ask: screen(AskPage),
    find: screen(FindPage),
    memory: screen(MemoryPage),
    new: { component: screen(NewPage), modal: true },
  },
  // In the gallery's order.
  widgets: { today, next, still, week, you, made, latest, ask },
})
