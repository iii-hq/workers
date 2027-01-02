/**
 * Workspaces that stay mounted while another one is on screen.
 *
 * The few used last keep their React state and their DOM, so coming back finds
 * the page as it was left. They cost memory and nothing else:
 *
 * - `Activity` runs the cleanup of every effect in them, the way unmounting
 *   does: timers, observers, sockets, page commands and store subscriptions
 *   stop, in the console's pages and in workers' pages alike. Hiding with CSS
 *   would leave all of that running, since a page has no other sign to stop.
 *   On return the effects run again, which is what reads fresh data. Not every
 *   page survives that, so a worker's page has to say it does (`resumable`).
 * - A context change still reaches a hidden `Activity`, and the chat's context
 *   changes with every streamed token. So the tree is also suspended while
 *   hidden: React then keeps it as it is and renders none of it.
 *
 * What neither covers is in `useKeptWorkspaces`: popups live outside the
 * hidden DOM, media plays on, and an embedded page can't be told to stop.
 */

import {
  Activity,
  type ReactNode,
  type RefObject,
  type SyntheticEvent,
  use,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { dropWithdrawnDirty, setTabsOutOfSight } from '@/lib/workspace-guards'

/** Mounted at once, the one on screen included. Each costs its page's memory. */
export const MAX_KEPT_WORKSPACES = 3

/**
 * A page's way to say it can't wait out of sight right now, because its effect
 * cleanup ends something its state still shows as running.
 */
export const UNMOUNT_WHEN_LEFT = { 'data-unmount-when-left': '' }

/**
 * Holds a workspace back: an iframe's scripts run on with nobody looking, and
 * an open dialog starts over on return, while it looks as if it had waited.
 * Most set themselves up in an effect on `open`: what was typed would be gone,
 * and a sign-in would begin a second time.
 */
const CANT_WAIT = [
  'iframe:not([sandbox=""])',
  ':is([role="dialog"], [role="alertdialog"])[data-open]',
  '[data-unmount-when-left]',
].join()

/** `kept`, most recent first, once `shown` is on screen and `open` are left. */
export function keepRecent(
  kept: readonly string[],
  shown: string,
  open: readonly string[],
): readonly string[] {
  const next = [
    shown,
    ...kept.filter((id) => id !== shown && open.includes(id)),
  ].slice(0, MAX_KEPT_WORKSPACES)
  return next.length === kept.length && next.every((id, i) => id === kept[i])
    ? kept
    : next
}

/** The pane that answered for a popup, during one `ownerOf` call. */
let answered: HTMLElement | null = null

/**
 * For every pane's root. React hands an event inside a popup to the popup's
 * React ancestors, wherever its DOM is, so a pane hears one sent to a popup of
 * its own. `encrypted` is an event only a protected video fires by itself.
 */
export const answerForPopups = {
  onEncryptedCapture: (event: SyntheticEvent<HTMLElement>) => {
    answered = event.currentTarget
  },
}

function ownerOf(popup: Element): HTMLElement | null {
  answered = null
  popup.dispatchEvent(new Event('encrypted'))
  return answered
}

/**
 * Which workspaces to render: `active`, and those kept behind it. `panes`
 * holds them all; each pane names its workspace in `data-workspace-id`.
 */
export function useKeptWorkspaces(
  active: string,
  open: readonly string[],
  panes: RefObject<HTMLElement | null>,
): readonly string[] {
  const [kept, setKept] = useState<readonly string[]>([active])
  const next = keepRecent(kept, active, open)
  if (next !== kept) setKept(next)

  const previous = useRef<{ active: string; kept: readonly string[] }>({
    active,
    kept: next,
  })
  const drop = useCallback(
    (id: string) => setKept((ids) => ids.filter((other) => other !== id)),
    [],
  )

  // Before paint, so nothing of the workspace left behind shows or plays on.
  useLayoutEffect(() => {
    const left = previous.current.active
    // Unsaved work goes with the page that held it. What a page didn't take
    // back when it was hidden it keeps somewhere else, and that stays.
    for (const id of previous.current.kept)
      if (!next.includes(id)) dropWithdrawnDirty(id)
    previous.current = { active, kept: next }
    setTabsOutOfSight(next.filter((id) => id !== active))
    if (left === active || !panes.current) return

    // The workspace left behind: its pane, and its popups wherever they are.
    const behind: Element[] = []
    for (const pane of panes.current.querySelectorAll<HTMLElement>(
      '[data-workspace-id]',
    ))
      if (pane.dataset.workspaceId === left) behind.push(pane)
    for (const popup of document.body.children) {
      if (popup.contains(panes.current)) continue
      const owner = ownerOf(popup)
      if (!owner) continue
      const { workspaceId } = owner.dataset
      popup.toggleAttribute('data-out-of-sight', workspaceId !== active)
      if (workspaceId === left) behind.push(popup)
    }
    for (const part of behind) {
      if (part.contains(document.activeElement))
        (document.activeElement as HTMLElement).blur()
      for (const media of part.querySelectorAll<HTMLMediaElement>(
        'video, audio',
      ))
        media.pause()
      if (part.querySelector(CANT_WAIT)) drop(left)
    }
  }, [active, next, panes, drop])

  // Back on screen, a page says again what is unsaved in it. What it took back
  // and doesn't repeat was saved meanwhile.
  useEffect(() => dropWithdrawnDirty(active), [active])

  // In an order that never changes: moving a DOM node resets its scroll.
  return [...next].sort()
}

/** Never settles, and holds on to nobody who waits for it. */
// biome-ignore lint/suspicious/noThenProperty: `use` takes anything with one.
const NEVER = { then() {} } as unknown as Promise<never>

/** Suspends for as long as `when` holds, which keeps `children` as they are. */
function Still({ when, children }: { when: boolean; children: ReactNode }) {
  if (when) use(NEVER)
  return children
}

export function KeptWorkspace({
  shown,
  children,
}: {
  shown: boolean
  /** Ignored while hidden: the last ones shown stay. */
  children: ReactNode
}) {
  return (
    <Activity mode={shown ? 'visible' : 'hidden'}>
      <Still when={!shown}>{children}</Still>
    </Activity>
  )
}
