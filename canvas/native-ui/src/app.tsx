/**
 * The canvas worker's screens in the iii app. Published by src/native_ui.rs
 * as canvas/native.js.
 *
 * Only a page that says what a canvas is, until the screens themselves are
 * here (phase 5 of the plan): it calls nothing.
 */

import { defineApp, EmptyState, Page } from '@iii-dev/native-ui'

function RootPage() {
  return (
    <Page title="Canvas">
      <EmptyState
        testTag="empty"
        icon="layout-grid"
        title="No screens yet"
        description="Ask an agent to draw the screens of what you have in mind."
      />
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: RootPage } })
