import { useSyncExternalStore } from 'react'

const subscribe = (listener: () => void) => {
  document.addEventListener('visibilitychange', listener)
  return () => document.removeEventListener('visibilitychange', listener)
}
const read = () => document.visibilityState !== 'hidden'

/** Whether this browser tab is the one on screen. */
export function useDocumentVisible(): boolean {
  return useSyncExternalStore(subscribe, read, read)
}
