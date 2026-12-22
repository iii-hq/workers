/**
 * The sentinel worker's native UI for the iii app: what needs a person now,
 * what it keeps quiet, a problem with its cause and its fix, an agent looking
 * into one, a single error, the day as lanes, and widgets. Published by
 * src/native_ui.rs as sentinel/native.js; it needs catalogue 6 (iii.chat).
 *
 * What an error said and what an agent wrote are texts from outside: they are
 * shown as texts and never run, opened or read as Markdown.
 */

import { defineApp } from '@iii-dev/native-ui'
import { DayPage } from './pages/day'
import { ErrorPage } from './pages/error'
import { ProblemPage } from './pages/one'
import { QuietPage } from './pages/quiet'
import { RootPage, TodayPage } from './pages/root'
import { SilencePage } from './pages/silence'
import { screen } from './ui'
import { found, hours, looking, need, problem, silenced, step, today } from './widgets'

defineApp({
  catalog: 6,
  pages: {
    root: screen(RootPage),
    today: screen(TodayPage),
    quiet: screen(QuietPage),
    problem: screen(ProblemPage),
    day: screen(DayPage),
    error: screen(ErrorPage),
    silence: { component: screen(SilencePage), modal: true },
  },
  widgets: { need, problem, looking, step, hours, silenced, found, today },
})
