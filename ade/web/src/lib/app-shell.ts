/**
 * Which shell this page booted (`shellForHash`): one surface alone, one
 * chat's window or the workspace. They never share a document, so an address
 * that names another one reloads the page (`main.tsx`).
 */

import {
  hashForChatWindow,
  normalizeLegacyControlPlaneHash,
  replaceHash,
  shellForHash,
} from '@/hooks/use-hash-route'
import { chatWindowSession } from '@/lib/chat-window-identity'
import { leaveWindow } from '@/lib/chat-window-leaving'
import { deepLinkScreen } from '@/lib/workspace-tabs'

export function bootShell(hash: string): string {
  const chat = chatWindowSession()
  return chat === null ? (shellForHash(hash) ?? 'app') : `chat:${chat}`
}

export function leavesShell(shell: string, hash: string): boolean {
  // A deep link in a chat's window is a command, not a new address: App opens
  // the screen, in the main window if there is one.
  if (shell.startsWith('chat:') && deepLinkScreen(hash) !== null) return false
  const now = shellForHash(hash)
  return now !== null && now !== shell
}

/** Where this page is in the browser's history, if the browser says so. */
const stepNow = () => window.navigation?.currentEntry

/**
 * Follow the address: another shell's boots there, by a reload. A chat's
 * window that has to stay goes back to the step it was at, whichever way the
 * person went. Where that step is gone, or the browser counts none, the new
 * one gets this chat's address.
 */
export function followAddresses(shell: string): () => void {
  let own = stepNow()
  let leaving = false
  const onHashChange = () => {
    let { hash } = window.location
    const migrated = normalizeLegacyControlPlaneHash(hash)
    if (migrated) {
      replaceHash(migrated)
      hash = migrated
    }
    if (!leavesShell(shell, hash)) {
      own = stepNow()
      return
    }
    const reload = () => window.location.reload()
    const chat = chatWindowSession()
    if (chat === null) {
      reload()
      return
    }
    const left = leaveWindow(reload)
    if (leaving) return
    leaving = true
    void left.then((gone) => {
      leaving = false
      if (gone || !leavesShell(shell, window.location.hash)) return
      const now = stepNow()
      const home = window.navigation
        ?.entries()
        .find((step) => step.key === own?.key)
      if (now && home && home.index !== now.index)
        window.history.go(home.index - now.index)
      else {
        replaceHash(hashForChatWindow(chat))
        own = now
      }
    })
  }
  window.addEventListener('hashchange', onHashChange)
  return () => window.removeEventListener('hashchange', onHashChange)
}
