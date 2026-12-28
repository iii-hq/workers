import { createPrefStore } from '@iii-workers/editor-prefs'
import { createContext, useEffect, useSyncExternalStore } from 'react'

/** Whether a pull request or an issue opens in the console, on this device. */
const prefs = createPrefStore<{ openItemsHere: boolean }>({
  key: 'iii::open-items',
  event: 'iii:open-items',
  defaults: { openItemsHere: true },
  parse: (value) => ({ openItemsHere: value.openItemsHere !== false }),
})
export const useOpenItemsHere = prefs.use

/**
 * May be the address of a pull request or an issue: it has a number. What they
 * look like is known by the workers, and nobody asks them before such a link
 * shows. One that leads to a comment is for the website, which can go there.
 */
export function mayBeItem(address: string): boolean {
  if (!URL.canParse(address)) return false
  const { protocol, pathname, search, hash } = new URL(address)
  return /^https?:$/.test(protocol) && !search && !hash && /\d/.test(pathname)
}

/** Opens it, or says that it can't: it is none, or nobody is signed in there. */
type Opener = (address: string) => boolean
const NOBODY: Opener = () => false
let opener = NOBODY

/** For the one who has the accounts at hand. */
export function setItemOpener(next: Opener): () => void {
  opener = next
  return () => {
    if (opener === next) opener = NOBODY
  }
}

/**
 * Opens a pull request or an issue on its page beside the chat. `false` where
 * that isn't wanted or can't be: then the website has it. Known at once, since
 * a browser opens a new tab only right after a click.
 */
export const openItemHere = (address: string): boolean =>
  prefs.read().openItemsHere && mayBeItem(address) && opener(address)

/**
 * What lies above the page, as a phone's drawer does, has to go when something
 * in it opens an item. Called after `openItemHere`.
 */
export const WhenItemOpens = createContext<() => void>(() => {})

let isNeeded = false
const listeners = new Set<() => void>()
const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** The accounts are read once something shows that can be opened. */
export function useNeedsOpener(needs: boolean): void {
  useEffect(() => {
    if (!needs || isNeeded) return
    isNeeded = true
    for (const listener of listeners) listener()
  }, [needs])
}

export function useIsOpenerNeeded(): boolean {
  const [{ openItemsHere }] = useOpenItemsHere()
  return useSyncExternalStore(subscribe, () => isNeeded) && openItemsHere
}
