import { useEffect } from 'react'
import { toastManager } from '@/components/ui/Toast'
import {
  isOwnActivation,
  listWays,
  NOT_SAVED,
  onWaysChanged,
  sameActivation,
  setWay,
  type Way,
} from '@/lib/notices/ways'

const ID = 'notifications-way'
const OFF = 'notifications-way-off'
const description = 'Changed in the app or by a program.'

export function WayToasts() {
  useEffect(() => {
    let current: Way | undefined
    const undo = async (way: Way) => {
      try {
        // Off applies to whichever way is on. We may have missed a change.
        const { on } = await listWays()
        if (current !== way) return
        if (sameActivation(way, on)) await setWay()
        if (current === way) toastManager.close(ID)
      } catch {
        toastManager.add({ title: NOT_SAVED })
      }
    }

    const stop = onWaysChanged(({ before, now, why }) => {
      // Letting titles through doesn't switch a way on again.
      if (now && sameActivation(now, before)) return
      current = now
      if (now) {
        toastManager.close(OFF)
        if (isOwnActivation(now)) {
          toastManager.close(ID)
          return
        }
        toastManager.add({
          id: ID,
          timeout: 0,
          priority: 'high',
          title: `Your notices now go to “${now.name}” too`,
          description,
          actionProps: { children: 'Undo', onClick: () => void undo(now) },
        })
      } else {
        toastManager.close(ID)
        if (before && why === 'other-worker') {
          toastManager.add({
            id: OFF,
            timeout: 0,
            priority: 'high',
            title: `“${before.name}” is off: another worker answers under its function`,
            description,
          })
        }
      }
    })
    return () => {
      stop()
      current = undefined
      toastManager.close(ID)
      toastManager.close(OFF)
    }
  }, [])
  return null
}
