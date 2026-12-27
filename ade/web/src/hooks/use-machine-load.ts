import { useEffect, useState } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import { loadOf, type MachineLoad, withSample } from '@/lib/machine-load'
import { subscribeObserved } from '@/lib/observe-events'

/** The worker samples every second while observed: too restless to read. */
const SHOW_EVERY_MS = 3_000
/** Disks fill slowly, but they come and go. */
const READ_EVERY_MS = 30_000
/** After a read that brought nothing. */
const RETRY_MS = 6_000

/**
 * The load of the engine's machine while `enabled`; null before the first
 * answer, and again once it is off, so that old figures never pass for new
 * ones. Observing makes the `system` worker sample every second, so callers
 * enable it only while the figures are on screen.
 */
export function useMachineLoad(enabled: boolean): MachineLoad | null {
  const [load, setLoad] = useState<MachineLoad | null>(null)
  useEffect(() => {
    if (!enabled) return
    let over = false
    let off: (() => void) | undefined
    let latest: MachineLoad | null = null
    let shownAt = 0
    let askedAt = 0
    let asked = 0
    const show = (next: MachineLoad | null) => {
      latest = next
      shownAt = Date.now()
      setLoad(next)
    }
    const read = async () => {
      askedAt = Date.now()
      asked += 1
      const mine = asked
      try {
        const client = await getIiiClient()
        const next = loadOf(await client.call('system::snapshot', {}))
        if (!over && mine === asked && next) show(next)
      } catch {
        // The samples go on, and one of them asks again.
      }
    }
    subscribeObserved(
      'system::on-sample',
      {},
      (event) => {
        if (over) return
        const now = Date.now()
        if (now - askedAt >= (latest ? READ_EVERY_MS : RETRY_MS)) void read()
        if (latest && now - shownAt >= SHOW_EVERY_MS)
          show(withSample(latest, event))
      },
      { handler: 'iii::console::machine-load' },
    )
      .then((dispose) => {
        if (over) dispose()
        else off = dispose
      })
      .catch(() => {})
    void read()
    return () => {
      over = true
      off?.()
      setLoad(null)
    }
  }, [enabled])
  return load
}
