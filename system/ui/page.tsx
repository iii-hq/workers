/**
 * Entry of the system worker's console UI, served as a `script` asset (see
 * src/ui.rs): "Machine", a section of a chat's Context panel. The slot is
 * newer than some consoles; one without it gets no section.
 */

import type { Host } from '@iii-dev/console-ui'
import { registerMachineSection } from './src/machine-section'

export default function setup(host: Host) {
  return registerMachineSection(host)
}
