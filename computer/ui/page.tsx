/**
 * Entry for the computer worker's injected console UI — compiled by esbuild
 * (react + @iii-dev/console-ui external) into dist/page.js and served as a
 * `script` asset, one `ade::ui::asset` observer (see src/ui.rs). The
 * stylesheet is its own `style` asset, computer/styles.css — the console
 * mounts and link-swaps it, styles-before-scripts on boot.
 *
 * `setup(host)` registers five contributions:
 * - src/page/ — the `computer` page: session rail plus a screencast-fed
 *   live desktop that forwards clicks, scroll and typing as `computer::act`;
 *   drill-in flow (list ⇄ viewport) when the pane is narrow.
 * - src/function-call-message/ — how every `computer::*` call renders in
 *   chat and the traces span tab.
 * - src/overlay/ — the live preview: corner desktops of the sessions an agent
 *   of the chat on screen drives (`computer::act`, `computer::run`), like the browser and
 *   ios-simulator workers'; expanding one opens the page.
 * - src/lib/snapshots — puts a person's SnapShots into the draft of a chat, or
 *   asks where one goes when a worker would take it (src/overlay/SnapShotQuestion).
 *
 * The page declares its configuration id so the Console adds the standard
 * settings action. Its purpose-built form ships with the Console's shared
 * configuration-form asset.
 *
 * Registrations go through `host` so the loader disposes them on hot reload /
 * worker disconnect.
 */

import type { Host } from '@iii-dev/console-ui'
import { createComputerRenderer } from './src/function-call-message'
import { registerSnapshots } from './src/lib/snapshots'
import { ComputerOverlay } from './src/overlay/ComputerOverlay'
import { SnapShotQuestion } from './src/overlay/SnapShotQuestion'
import { ComputerPage } from './src/page'
import { registerComputerPalette } from './src/page/palette'

export default function setup(host: Host) {
  host.pages.register({
    id: 'computer',
    title: 'computer',
    configurationId: 'computer',
    render: (props) => <ComputerPage host={host} {...props} />,
  })

  registerComputerPalette(host)

  host.functionCalls.register(createComputerRenderer(host))

  // A console without the overlays slot shows no preview; the page still
  // reaches every session.
  host.overlays?.register({ id: 'computer-live', render: (props) => <ComputerOverlay host={host} {...props} /> })

  // Without that slot nobody could be asked: each goes into the draft.
  host.overlays?.register({ id: 'computer-snapshot', render: SnapShotQuestion })
  return registerSnapshots(host, host.overlays !== undefined)
}
