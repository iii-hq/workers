/**
 * Entry for the iii-cloud worker's injected console UI: esbuild bundles it
 * (react + @iii-dev/console-ui external) into dist/page.js, served as the
 * `iii-cloud/page.js` asset next to ../styles.css.
 *
 * `setup(host)` registers the `iii-cloud` page, the chat renderers of
 * connect/check/secret/deploy/watch, the configuration form, the alerts
 * overlay and one palette command. See tech-specs/2026-11-iii-cloud-worker/spec.md §14.
 */

import type { Host } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { Cloud } from '@iii-workers/icons'
import { createConfigForm } from './src/ConfigForm'
import { createCloudRenderer } from './src/cards'
import { createHub } from './src/hub'
import { PAGE_ID } from './src/model'
import { CloudOverlay } from './src/ProductionCards'

export default function setup(host: Host) {
  const hub = createHub(host)
  const Page = pageFromModule<typeof import('./page-body')>(host, 'iii-cloud/page-body.js', {
    title: 'Cloud',
    icon: <Cloud size={16} />,
    className: 'iii-cloud-shell',
    headerClassName: 'cl-head',
  })
  host.pages.register({
    id: PAGE_ID,
    title: 'iii cloud',
    configurationId: 'iii-cloud',
    render: (props) => <Page {...props} hub={hub} />,
  })
  host.functionCalls.register(createCloudRenderer(host, hub))
  // A console without the overlays slot shows no alerts; the page and its cards still say the same.
  host.overlays?.register({ id: 'iii-cloud-alerts', render: () => <CloudOverlay host={host} /> })
  host.configForms.register('iii-cloud', createConfigForm(host))
  host.commands?.register(PAGE_ID, [
    {
      id: 'open',
      title: 'Open iii cloud',
      detail: 'Sign in, check readiness, and deploy to iii cloud',
      keywords: ['cloud', 'deploy', 'readiness', 'secrets'],
      run: () => host.panels?.open({ pageId: PAGE_ID, context: {} }),
    },
  ])
}
