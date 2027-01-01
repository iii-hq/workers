/**
 * The cron worker's native app for the iii app (ide/projects/
 * state-cron-native-ui/cron.md): what runs next and every schedule on one
 * time axis, the week by hour, a schedule with its runs, and a new one as a
 * sentence; and what the Chat shows where one was made. Published by
 * src/native_ui.rs as cron/native.js; it needs
 * catalogue 5 (Countdown, Timeline, HeatGrid, Sentence, TimePicker).
 *
 * The worker does every sum that needs a timezone and the host writes every
 * time: the script carries epoch milliseconds between the two (src/model).
 */

import { defineApp } from '@iii-dev/native-ui'
import { schedule } from './message'
import { NewPage } from './pages/new'
import { RootPage } from './pages/root'
import { SchedulePage } from './pages/schedule'
import { WeekPage } from './pages/week'
import { screen } from './ui'
import { day, last, next, soon, today } from './widgets'

defineApp({
  catalog: 5,
  pages: {
    root: screen(RootPage),
    schedule: screen(SchedulePage),
    week: screen(WeekPage),
    new: { component: screen(NewPage), modal: true },
  },
  // In the gallery's order.
  widgets: { next, today, soon, last, day },
  messages: [schedule],
})
