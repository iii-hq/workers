/**
 * Entry for the devices worker's console UI (src/ui.rs serves the built
 * dist/page.js as a `script` asset of `ade::ui::asset`, and styles.css as a
 * `style` asset).
 *
 * - src/DevicesPage.tsx: what is open or on its way, beside one live device.
 * - src/video.ts: the pool's picture stream, decoded into a canvas.
 * - src/config.tsx: the pools in the settings.
 */

import type { Host, SecretKeyFieldProps } from '@iii-dev/console-ui'
import type { ComponentType } from 'react'
import { createPoolsForm } from './src/config'
import { DevicesPage } from './src/DevicesPage'
import { closeRenderer, screenshotRenderer } from './src/renderer'

export default function setup(host: Host) {
  host.pages.register({
    id: 'devices',
    title: 'Devices',
    configurationId: 'devices',
    render: (props) => <DevicesPage host={host} {...props} />,
  })
  // The console's own field for a secret, on consoles that have it.
  const secretField = host.components?.SecretKeyField as ComponentType<SecretKeyFieldProps> | undefined
  host.configForms.register('devices', createPoolsForm(host.iii, secretField))
  host.functionCalls.register(screenshotRenderer)
  host.functionCalls.register(closeRenderer)
}
