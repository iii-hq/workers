/**
 * Entry for the iii-directory worker's injected console UI — compiled by
 * esbuild (react + @iii-dev/console-ui external) into dist/page.js and
 * served as a `script` asset of `ade::ui::asset` (see src/ui.rs). The
 * stylesheet is its own `style` asset: ../styles.css ships as
 * iii-directory/styles.css.
 *
 * `setup(host)` composes the worker's four console contributions, one
 * module each:
 *
 * - src/page/             — the skills & agent profiles browser/editor
 * - src/configuration/    — custom form for the `iii-directory` configuration entry
 * - src/function-call/    — how directory::* function calls render in chat/traces
 * - src/composer/         — a profile's run settings in the composer
 *
 * Registrations go through `host` so the loader disposes them on hot
 * reload / worker disconnect.
 */

import type { Host } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { Library as LibraryIcon } from '@iii-workers/icons'
import { createProfileOptionsControl } from './src/composer/profile-options'
import { DirectoryConfigForm } from './src/configuration'
import { createDirectoryCallRenderer } from './src/function-call'
import { registerDirectoryPalette } from './src/page/palette'
import { PAGE_TITLE } from './src/page/title'
import { createSearchCallRenderer } from './src/search/search-card'

/**
 * The pre-generate hook's transcript annotations (`origin.directory`) stay
 * in the durable data for traces and measurement but render nothing in
 * chat: the null renderer SUPPRESSES the console's fallback summary row —
 * without it every generation would print "directory · hint injected"/
 * "directory · skipped" lines.
 */
function DirectoryPassLine() {
  return null
}

export default function setup(host: Host) {
  host.pages.register({
    id: 'directory',
    title: PAGE_TITLE,
    configurationId: 'iii-directory',
    resumable: true,
    render: pageFromModule<typeof import('./page-body')>(host, 'iii-directory/page-body.js', {
      title: PAGE_TITLE,
      icon: <LibraryIcon />,
      className: 'dir-shell',
      description: 'Agent profiles, the skills they read, and kits that install both',
    }),
  })

  registerDirectoryPalette(host)

  host.functionCalls.register(createDirectoryCallRenderer(host))
  host.functionCalls.register(createSearchCallRenderer())

  host.configForms.register('iii-directory', DirectoryConfigForm)

  host.chat?.registerTranscriptRenderer?.({
    id: 'directory',
    render: DirectoryPassLine,
  })

  // A profile's run settings (frontmatter options): a gear beside the agent picker; consoles without that
  // placement put it in the Options list, older ones lack the slot.
  host.chat?.registerComposerControl?.({
    id: 'profile-options',
    placement: 'agent',
    render: createProfileOptionsControl(host),
  })
}
