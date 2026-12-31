import type { ExtensionIii } from '@iii-dev/console-ui'
import { useEffect, useState, useSyncExternalStore } from 'react'
import { hasMemory, intervalOf, loadOf, type MachineLoad, withSample } from './machine-load'

/** The worker samples every second while observed: too restless to read. */
const SHOW_EVERY_MS = 3_000
/** Samples that stop coming: the worker hangs, or the engine is gone. */
const SILENT_AFTER_MS = 30_000
/** A worker that doesn't answer by then has no figures to show. */
const ANSWER_WITHIN_MS = 10_000

/** Two panels in one tab each follow with a handler of their own. */
let followers = 0

/**
 * The load of the engine's machine while `enabled` and the tab is in front;
 * null before the first answer, and again once it is off or the samples stop,
 * so that old figures never pass for new ones. One snapshot says what a sample
 * leaves out (the size of the memory, asked for again if it could not be read);
 * everything after it comes with the samples. Observing makes the worker sample every second, so it is followed
 * only while the figures are on screen.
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
    let reading = false
    let silence: number | undefined
    const show = (next: MachineLoad | null) => {
      latest = next
      shownAt = Date.now()
      setLoad(next)
    }
    const heard = (interval = 0) => {
      window.clearTimeout(silence)
      // The worker can be set to sample less often than that.
      const wait = Math.max(SILENT_AFTER_MS, 2 * interval)
      silence = window.setTimeout(() => {
        show(null)
        // The next sample counts at once.
        shownAt = 0
      }, wait)
    }
    const read = async () => {
      reading = true
      const answer = await iii
        .call('system::snapshot', {}, { timeoutMs: ANSWER_WITHIN_MS })
        .then(loadOf, () => null)
      reading = false
      // A second read that fails takes nothing away: the samples go on.
      if (!over) show(answer ?? latest)
    }
    followers += 1
    const handler = `iii::system-ui::load-${followers}`
    const offHandler = iii.on(handler, (event) => {
      if (over) return
      heard(intervalOf(event))
      if (reading || Date.now() - shownAt < SHOW_EVERY_MS) return
      // Something to ask for again: all of it after a read that failed, or
      // the size of a memory that could not be read then and can be now.
      if (!latest || (!latest.memory && hasMemory(event))) void read()
      else show(withSample(latest, event))
    })
    const offObserver = iii.observe('system::on-sample', `${handler}::${iii.browserId}`)
    heard()
    void read()
    return () => {
      over = true
      window.clearTimeout(silence)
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
