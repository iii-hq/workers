/**
 * Entry for the android worker's console UI (src/ui.rs serves the built
 * dist/page.js as a `script` asset of `ade::ui::asset`, and styles.css as a
 * `style` asset).
 *
 * The page is `@iii-workers/device-ui`'s, shared with ios-simulator and devices:
 * one of those that run serves it, with the devices of all.
 */

import type { Host } from '@iii-dev/console-ui'
import { registerScreenshots, serveDevices } from '@iii-workers/device-ui'

export default function setup(host: Host) {
  registerScreenshots(host, 'android')
  return serveDevices(host, 'android')
}
