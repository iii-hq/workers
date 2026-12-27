/** Going to a page of the app, and knowing when the person came back from one. */

import { createSignal, iii, type JsonObject } from '@iii-dev/native-ui'

const [returns, setReturns] = createSignal(0)

/** Goes up each time a page over another one is left: what the one under it read may be old. */
export { returns }

export function go(page: string, params?: JsonObject): void {
  void iii.nav.push(page, params).then(() => setReturns((n) => n + 1))
}
