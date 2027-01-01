/**
 * What this worker publishes today: its message in the Chat (message.tsx).
 *
 * Storage itself is still a screen of the iii app's: this bundle has nothing to open, so its descriptor has no app
 * (src/native_ui.rs), and the root page below is only there because a bundle has one. The pages that will take its
 * place are in screens.tsx, which no released build serves.
 */
import { defineApp, Page } from '@iii-dev/native-ui'
import { file } from './message'

defineApp({ pages: { root: () => <Page title="Storage" /> }, messages: [file] })
