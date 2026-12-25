// Which project this screen is on (D-226). The machine has one in use, the last that anybody took up: another screen, an
// agent, the CLI. A screen stays on the one its person opened there, so each call from it says the environment.
import type { Host } from '@iii-dev/console-ui'

const PLACE = 'iii-cloud:place'
const places = new WeakMap<Host, string>()

/** The environment this screen is on; '' before a project was opened here: it goes by what the machine has. */
export const placeOf = (host: Host) => places.get(host) ?? ''

/** Kept with the tab, so a reload of it comes back to the same project. */
export function stayOn(host: Host, environment: string) {
  if (!places.has(host)) return
  places.set(host, environment)
  try {
    if (environment) sessionStorage.setItem(PLACE, environment)
    else sessionStorage.removeItem(PLACE)
  } catch {
    // no storage: a reload goes by what the machine has
  }
}

/** The host of this worker's page: what it asks of iii cloud's worker says where the screen is. */
export function onScreen(host: Host): Host {
  const call: Host['iii']['call'] = (id, payload, options) => {
    const here = id.startsWith('iii-cloud::') ? placeOf(own) : ''
    return host.iii.call(id, here ? { ...payload, _screen: here } : payload, options)
  }
  // The console hands it over frozen: these stand in front of it.
  const iii: Host['iii'] = Object.create(host.iii, { call: { value: call }, trigger: { value: call } })
  const own: Host = { ...host, iii }
  let kept: string | null = null
  try {
    kept = sessionStorage.getItem(PLACE)
  } catch {
    // no storage
  }
  places.set(own, kept ?? '')
  return own
}
