/**
 * Entry for the memory worker's injected console UI — compiled by esbuild
 * (react + @iii-dev/console-ui external) into dist/page.js and served over
 * a `ade::ui::asset` script observer (see src/ui.rs). The stylesheet is
 * its own asset: ../styles.css ships as a `style` asset, memory/styles.css —
 * the console mounts and link-swaps it, styles-before-scripts on boot.
 *
 * `setup(host)` registers the palette and the page. The page body loads
 * from memory/page-body.js on first open.
 * The palette can search banks and memories immediately.
 *
 * The page declares its configuration id so the Console adds the standard
 * settings action. Its purpose-built form ships with the Console's shared
 * configuration-form asset. Memory ships no custom chat cards.
 *
 * Registrations go through `host` so the loader disposes them on hot
 * reload / worker disconnect.
 */

import type { Host } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { Brain } from '@iii-workers/icons'
import { registerMemoryPalette } from './src/page/palette'

export default function setup(host: Host) {
  host.pages.register({
    id: 'memory',
    title: 'memory',
    configurationId: 'memory',
    resumable: true,
    render: pageFromModule<typeof import('./page-body')>(host, 'memory/page-body.js', {
      title: 'Memory',
      icon: <Brain size={16} />,
      className: 'mem-ui-shell',
      description: 'Banks of rules and memories, injected per turn',
    }),
  })
  registerMemoryPalette(host)
}
