/**
 * What a device worker's page script registers: the page, the live preview, and
 * the chat card for its screenshots.
 *
 * There is one page for all devices, iOS simulators and Android emulators of
 * this machine and those of other computers. Each worker has it; one of them
 * serves it.
 */

import type { Host } from '@iii-dev/console-ui'
import { WORKERS, type WorkerId } from './lib/api'
import { type PageWorker, serveOnePage } from './lib/onePage'
import { DeviceOverlay } from './overlay/DeviceOverlay'
import { DevicesPage } from './page/DevicesPage'
import { screenshotRenderer } from './renderer'

export { WORKERS, type WorkerId } from './lib/api'
export { AndroidIcon, AppleIcon } from './lib/icons'
export { useLocalOffers } from './lib/useLocalOffers'
export * from './remote/api'
export { type Remote, useRemote } from './remote/useRemote'

/**
 * Serve the page and the live preview, unless another worker's script does.
 * Returns what ends it: hand it back from the script's `setup`.
 */
export function serveDevices(host: Host, worker: PageWorker): () => void {
  return serveOnePage(worker, () => {
    const page = host.pages.register({
      id: worker,
      title: 'Devices',
      configurationId: worker,
      render: (props) => <DevicesPage host={host} {...props} />,
    })
    // A console without the overlays slot shows no preview; the page still
    // reaches the device.
    const overlay = host.overlays?.register({
      id: `${worker}-live`,
      render: (props) => <DeviceOverlay host={host} pageId={worker} shows={WORKERS} {...props} />,
    })
    return () => {
      page()
      overlay?.()
    }
  })
}

/** The chat card for the worker's screenshots: each worker's own, always. */
export function registerScreenshots(host: Host, worker: WorkerId): void {
  host.functionCalls.register(screenshotRenderer(worker))
}
