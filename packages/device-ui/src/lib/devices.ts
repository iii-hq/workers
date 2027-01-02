import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { DEFAULT_TENANT, type Device, DeviceApi, isMissingFunction, type WorkerId } from './api'

export interface Devices {
  devices: Device[]
  /** The workers that are installed. */
  workers: WorkerId[]
  /** Those that aren't, or are just restarting. */
  missing: WorkerId[]
  /** Those that are, and can't list their devices: no Android tools, say. */
  problems: { worker: WorkerId; headline: string; detail: string }[]
}

export const NOTHING: Devices = { devices: [], workers: [], missing: [], problems: [] }

const NAMES: Record<WorkerId, string> = {
  'ios-simulator': 'iOS simulators',
  android: 'Android emulators',
}

/**
 * The devices of `shows`. A worker that isn't installed is left out. One that
 * fails keeps the devices it had in `before`, with a word: a list that can't be
 * read once must not close the live phone.
 */
export async function readDevices(
  iii: ExtensionIii,
  tenant: string,
  shows: readonly WorkerId[],
  before: Devices = NOTHING,
): Promise<Devices> {
  // Tenants are ios-simulator's; Android knows only the default one.
  const asked = shows.filter((worker) => worker === 'ios-simulator' || tenant === DEFAULT_TENANT)
  const answers = await Promise.allSettled(asked.map((worker) => new DeviceApi(iii, worker, tenant).devices()))
  const found: Devices = { devices: [], workers: [], missing: [], problems: [] }
  answers.forEach((answer, i) => {
    const worker = asked[i]
    if (answer.status === 'fulfilled') {
      found.workers.push(worker)
      found.devices.push(...answer.value)
    } else if (isMissingFunction(answer.reason)) {
      found.missing.push(worker)
    } else {
      found.workers.push(worker)
      found.devices.push(...before.devices.filter((d) => d.worker === worker))
      found.problems.push({
        worker,
        headline: `Could not list the ${NAMES[worker]}`,
        detail: errorMessage(answer.reason),
      })
    }
  })
  return found
}

/** Whether one of `missing` answers by now. Cheap, unlike listing the others. */
export async function anyArrived(iii: ExtensionIii, missing: readonly WorkerId[]): Promise<boolean> {
  const asked = missing.map((worker) =>
    new DeviceApi(iii, worker, DEFAULT_TENANT).tenants().then(
      () => true,
      (err) => !isMissingFunction(err),
    ),
  )
  return (await Promise.all(asked)).includes(true)
}
