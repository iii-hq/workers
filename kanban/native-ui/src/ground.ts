/**
 * What a page stands on: the board read and kept while a page that needs it is on screen, and whether the app's root is
 * under it. A tab of the Viewer begins with a page of its own, with no root there: the host says so in its params.
 */

import {
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  iii,
  type JsonObject,
  on,
  onCleanup,
} from '@iii-dev/native-ui'
import { turnDay } from './pulse'
import { goLive, load, loadAgents, setNow } from './state'

const [roots, setRoots] = createSignal(0)
/** The app's own screen is there, seen or not. */
export const rooted = (): boolean => roots() > 0
/** Called by the root as it is made. */
export function asRoot(): void {
  setRoots((n) => n + 1)
  onCleanup(() => setRoots((n) => n - 1))
}

/** A page with no root under it: what it opens stays in its tab. */
export const isAlone = (params: JsonObject): boolean => params.alone === true || !rooted()
/** The params of a page opened over one that is `alone`: it is too. */
export const onward = (alone: boolean): JsonObject => (alone ? { alone: true } : {})

const [keepers, setKeepers] = createSignal(0)
/** How many times what changes began to be heard since somebody keeps it: what else is read is read then. 0: not yet. */
const [heard, setHeard] = createSignal(0)

export { heard }

/** Keeps the board, the agents' names and the clock while the app is seen, until the cleanup. */
export function keep(): () => void {
  setKeepers((n) => n + 1)
  return () => setKeepers((n) => n - 1)
}

createRoot(() => {
  const live = createMemo(() => keepers() > 0 && iii.env.visible)
  // Observe, then read; seen again observes and reads again.
  createEffect(() => {
    if (!live()) return
    onCleanup(goLive(() => setHeard((n) => n + 1)))
    onCleanup(() => setHeard(0))
    void loadAgents()
    setNow(Date.now())
    const tick = setInterval(() => {
      setNow(Date.now())
      turnDay(Date.now())
    }, 60_000)
    onCleanup(() => clearInterval(tick))
  })
  // Back online: what the bus said meanwhile is lost; read again.
  createEffect(
    on(
      () => iii.env.online,
      (now, before) => {
        if (!now || before !== false || !live()) return
        void load(true)
        setHeard((n) => n + 1)
      },
    ),
  )
})
