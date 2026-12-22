/**
 * The queue worker's native app for the iii app: what gave up and why, put
 * back in a tap, one by one or together, fixed when it needs it; how every
 * queue moves; and the rules of a named one as a sentence. Published by
 * src/native_ui.rs as queue/native.js; it needs catalogue 6 (DataGrid's
 * boxes, a page's shortcuts).
 *
 * The queue knows nothing of what its messages mean: `model/letters.ts`
 * reads them side by side. Every sum of time is the worker's clock and
 * counts (`queue::overview`); the script only divides them.
 */

import { defineApp } from '@iii-dev/native-ui'
import { AllPage } from './pages/all'
import { GaveUpPage } from './pages/gave-up'
import { MessagePage } from './pages/message'
import { RootPage } from './pages/needs'
import { QueuePage } from './pages/queue'
import { RulesPage } from './pages/rules'
import { SendPage } from './pages/send'
import { screen } from './ui'
import { all, day, gaveUp, live, needs, wait } from './widgets'

defineApp({
  catalog: 6,
  pages: {
    root: screen(RootPage),
    'gave-up': screen(GaveUpPage),
    message: screen(MessagePage),
    queue: screen(QueuePage),
    rules: screen(RulesPage),
    all: screen(AllPage),
    send: screen(SendPage),
  },
  // In the gallery's order.
  widgets: { needs, 'gave-up': gaveUp, wait, live, all, day },
})
