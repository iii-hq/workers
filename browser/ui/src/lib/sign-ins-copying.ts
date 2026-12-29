/**
 * One copying of sign-ins as the dialog drives it: what has to be cancelled
 * when it closes, also in the middle of a call, and that nothing is loaded
 * twice. Apart from the dialog, because none of it is about how it looks.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import {
  cancelSignIns,
  type LoadedSignIns,
  loadSignIns,
  offerSignIns,
  type SignInOffer,
  type SignInsInto,
} from './sign-ins'

export interface SignInsCopying {
  /** The dialog is there. React may close and open one that stays. */
  open(): void
  /** A code. Null when the dialog closed meanwhile: then it is cancelled already. */
  start(into: SignInsInto, address: string): Promise<SignInOffer | null>
  /** Pressed twice, it is the same loading. */
  load(): Promise<LoadedSignIns>
  /** The worker wipes what it has. `after` runs once it has: a profile that was
   * made for this may be gone. */
  close(after: () => void): void
}

export function signInsCopying(iii: ExtensionIii): SignInsCopying {
  let isOpen = true
  let ticket: string | null = null
  let loading: Promise<LoadedSignIns> | null = null
  let afterClose: () => void = () => {}

  const letGo = () => {
    const last = ticket
    ticket = null
    if (last === null) return
    // Unheard, it runs out by itself.
    cancelSignIns(iii, last).then(afterClose, () => undefined)
  }
  return {
    open() {
      isOpen = true
    },
    async start(into, address) {
      const offer = await offerSignIns(iii, into, address)
      ticket = offer.ticket
      loading = null
      if (isOpen) return offer
      letGo()
      return null
    },
    load() {
      if (ticket === null) return Promise.reject(new Error('there is nothing to load any more'))
      loading ??= loadSignIns(iii, ticket)
      return loading
    },
    close(after) {
      isOpen = false
      afterClose = after
      letGo()
    },
  }
}
