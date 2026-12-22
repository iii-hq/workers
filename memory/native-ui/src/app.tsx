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
import { BookPage } from './pages/book'
import { MemoryPage } from './pages/memory'
import { NewPage } from './pages/new'
import { screen } from './ui'

defineApp({
  catalog: 6,
  pages: {
    root: screen(BookPage),
    memory: screen(MemoryPage),
    new: { component: screen(NewPage), modal: true },
  },
})
