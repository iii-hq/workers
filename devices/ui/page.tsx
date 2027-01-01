/**
 * Entry for the devices worker's console UI (src/ui.rs serves the built
 * dist/page.js as a `script` asset of `ade::ui::asset`, and styles.css as a
 * `style` asset).
 *
 * The page is `@iii-workers/device-ui`'s, shared with ios-simulator and android:
 * one of those that run serves it, with the devices of all.
 * src/sources/ is the "Device sources" block in this worker's settings.
 */

import type { Host, SecretKeyFieldProps } from '@iii-dev/console-ui'
import { RemoteApi, serveDevices } from '@iii-workers/device-ui'
import type { ComponentType } from 'react'
import { PaidNotice } from './src/PaidNotice'
import { closeRenderer, screenshotRenderer } from './src/renderer'
import { createSourcesForm } from './src/sources/SourcesForm'

export default function setup(host: Host) {
  // The console's own field for a secret, on consoles that have it.
  const secretField = host.components?.SecretKeyField as ComponentType<SecretKeyFieldProps> | undefined
  host.configForms.register('devices', createSourcesForm(host, secretField))
  host.functionCalls.register(screenshotRenderer)
  host.functionCalls.register(closeRenderer)
  const api = new RemoteApi(host.iii)
  const paid = host.overlays?.register({ id: 'devices-paid', render: () => <PaidNotice host={host} api={api} /> })
  const page = serveDevices(host, 'devices')
  return () => {
    paid?.()
    page()
  }
}
