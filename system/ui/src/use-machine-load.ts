import type { ExtensionIii } from '@iii-dev/console-ui'
import { useEffect, useState, useSyncExternalStore } from 'react'
import { loadOf, type MachineLoad, withSample } from './machine-load'

/** The worker samples every second while observed: too restless to read. */
const SHOW_EVERY_MS = 3_000
/** Samples that stop coming: the worker hangs, or the engine is gone. */
const SILENT_AFTER_MS = 30_000
/** Twice the longest pause between samples that the worker can be set to. */
const SILENT_AT_LAST_MS = 1_200_000
/** A worker that doesn't answer by then has no figures to show. */
const ANSWER_WITHIN_MS = 10_000

/** Two panels in one tab each follow with a handler of their own. */
let followers = 0

/**
 * The load of the engine's machine while `enabled` and the tab is in front;
 * null before the first answer, and again once it is off or the samples stop,
 * so that old figures never pass for new ones. One snapshot says what a sample
 * leaves out (the size of the memory); everything after it comes with the
 * samples. Observing makes the worker sample every second, so it is followed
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
    let heardAt = 0
    let silence: number | undefined
    const show = (next: MachineLoad | null) => {
      latest = next
      shownAt = Date.now()
      setLoad(next)
    }
    const heard = () => {
      window.clearTimeout(silence)
      // The worker can be set to sample less often than that.
      const between = heardAt ? Date.now() - heardAt : 0
      heardAt = Date.now()
      const wait = Math.min(Math.max(SILENT_AFTER_MS, 2 * between), SILENT_AT_LAST_MS)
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
      if (!over) show(answer)
    }
    followers += 1
    const handler = `iii::system-ui::load-${followers}`
    const offHandler = iii.on(handler, (event) => {
      if (over) return
      heard()
      if (reading || Date.now() - shownAt < SHOW_EVERY_MS) return
      if (latest) show(withSample(latest, event))
      // A sample says the worker is there: ask it for the rest again.
      else void read()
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
