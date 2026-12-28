import type { ExtensionIii } from '@iii-dev/console-ui'
import { useEffect, useState, useSyncExternalStore } from 'react'
import { loadOf, type MachineLoad, withSample } from './machine-load'

/** The worker samples every second while observed: too restless to read. */
const SHOW_EVERY_MS = 3_000
/** Disks fill slowly, but they come and go. */
const READ_EVERY_MS = 30_000
/** After a read that brought nothing. */
const RETRY_MS = 6_000
/** A worker that doesn't answer by then has no figures to show. */
const ANSWER_WITHIN_MS = 10_000

/** Two panels in one tab each follow with a handler of their own. */
let followers = 0

/**
 * The load of the engine's machine while `enabled` and the tab is in front;
 * null before the first answer, and again once it is off or a read fails, so
 * that old figures never pass for new ones. Observing makes the worker sample every second,
 * so it is followed only while the figures are on screen.
 */
export function useMachineLoad(iii: ExtensionIii, enabled: boolean): MachineLoad | null {
  const [load, setLoad] = useState<MachineLoad | null>(null)
  const inFront = useSyncExternalStore(onVisibility, isVisible, () => true)
  const follows = enabled && inFront
  useEffect(() => {
    if (!follows) return
    let over = false
    let latest: MachineLoad | null = null
    let shownAt = 0
    let timer: number | undefined
    const show = (next: MachineLoad | null) => {
      latest = next
      shownAt = Date.now()
      setLoad(next)
    }
    const read = async () => {
      const answer = await iii
        .call('system::snapshot', {}, { timeoutMs: ANSWER_WITHIN_MS })
        .then(loadOf, () => null)
      if (over) return
      show(answer)
      timer = window.setTimeout(read, answer ? READ_EVERY_MS : RETRY_MS)
    }
    followers += 1
    const handler = `iii::system-ui::load-${followers}`
    const offHandler = iii.on(handler, (event) => {
      if (!over && latest && Date.now() - shownAt >= SHOW_EVERY_MS) show(withSample(latest, event))
    })
    const offObserver = iii.observe('system::on-sample', `${handler}::${iii.browserId}`)
    void read()
    return () => {
      over = true
      window.clearTimeout(timer)
      offObserver()
      offHandler()
      setLoad(null)
    }
  }, [iii, follows])
  return load
}

const isVisible = () => document.visibilityState !== 'hidden'
function onVisibility(listener: () => void) {
  document.addEventListener('visibilitychange', listener)
  return () => document.removeEventListener('visibilitychange', listener)
}
