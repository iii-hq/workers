import { useEffect, useState } from 'react'
import { getDefaultBackend } from '@/lib/backend'
import { fetchHomeRuntime } from '@/lib/home-runtime'
import { getIiiClient } from '@/lib/iii-client'
import type { RunningVersions } from '@/lib/release-stage'

/**
 * The versions behind this page: the ADE's from `/runtime`, the engine's from
 * its health check. The engine is asked again on every connection, so an
 * engine updated under an open page shows its new version.
 */
export function useRunningVersions(
  enabled = getDefaultBackend().id === 'real',
): RunningVersions {
  const [ade, setAde] = useState<string>()
  const [engine, setEngine] = useState<string>()

  useEffect(() => {
    if (!enabled) return
    let live = true
    let off: (() => void) | undefined
    void fetchHomeRuntime().then((runtime) => {
      if (live) setAde(runtime.adeVersion)
    })
    void getIiiClient()
      .then((client) => {
        if (!live) return
        off = client.addConnectionStateListener((state) => {
          if (state !== 'connected') return
          client
            .call<{ version?: unknown }>('engine::health::check', {})
            .then(({ version }) => {
              if (live)
                setEngine(typeof version === 'string' ? version : undefined)
            })
            // An engine without the function has no version to show.
            .catch(() => {})
        })
      })
      .catch(() => {})
    return () => {
      live = false
      off?.()
    }
  }, [enabled])

  return { devPage: enabled && import.meta.env.DEV, ade, engine }
}
