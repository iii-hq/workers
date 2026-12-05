import { useSyncExternalStore } from 'react'
import type { HostState, WebHost } from '../host/host'

/** The host's state (status, deck, toast, dialog, env), re-rendering as it changes. */
export function useHostState(host: WebHost): HostState {
  return useSyncExternalStore(host.subscribe, host.getState, host.getState)
}
