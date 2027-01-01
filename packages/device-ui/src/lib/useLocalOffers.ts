import type { Host } from '@iii-dev/console-ui'
import { useEffect, useState } from 'react'
import type { Offer, Platform } from '../remote/api'
import { DEFAULT_TENANT, WORKERS, type WorkerId } from './api'
import { whenWorkersChange } from './arrivals'
import { type Devices, readDevices } from './devices'

const PLATFORM: Record<WorkerId, Platform> = { 'ios-simulator': 'ios', android: 'android' }
const WITHOUT: Record<WorkerId, string> = {
  'ios-simulator': 'It needs a Mac with Xcode and the ios-simulator worker.',
  android: 'It needs Android Studio’s tools and the android worker.',
}

/** What this machine has itself: by the workers that drive it. */
export function offersOf({ missing, problems }: Devices): Offer[] {
  return WORKERS.map((worker) => {
    const lacks = missing.includes(worker) ? WITHOUT[worker] : problems.find((p) => p.worker === worker)?.detail
    return { platform: PLATFORM[worker], ...(lacks ? { missing: lacks } : {}) }
  })
}

export function useLocalOffers(host: Host): Offer[] {
  const [offers, setOffers] = useState<Offer[]>([])
  useEffect(() => {
    let stopped = false
    const look = () =>
      void readDevices(host.iii, DEFAULT_TENANT, WORKERS).then((found) => !stopped && setOffers(offersOf(found)))
    look()
    const off = whenWorkersChange(host, 'local-offers', look)
    return () => {
      stopped = true
      off()
    }
  }, [host])
  return offers
}
