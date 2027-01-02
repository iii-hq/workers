import { useEffect, useState } from 'react'
import { getDefaultBackend } from '@/lib/backend'
import { fetchHomeRuntime } from '@/lib/home-runtime'
import { getIiiClient } from '@/lib/iii-client'
import {
  type RunningVersions,
  releaseStage,
  stageIcon,
} from '@/lib/release-stage'

/**
 * The versions behind this page: the ADE's from `/runtime`, the engine's from
 * its health check. The engine is asked again on every connection, so an
 * engine updated under an open page shows its new version, and one that
 * doesn't answer shows none rather than the last one's.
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
    let retry: number | undefined
    let connections = 0

    const readAde = () => {
      void fetchHomeRuntime().then(({ adeVersion }) => {
        if (live && adeVersion) setAde(adeVersion)
      })
    }
    // A failed bootstrap isn't cached: ask again, as the engine indicator does.
    const connect = (attempt: number) => {
      void getIiiClient()
        .then((client) => {
          if (!live) return
          off = client.addConnectionStateListener((state) => {
            if (state !== 'connected') return
            readAde()
            const connection = ++connections
            const show = (version?: unknown) => {
              if (live && connection === connections)
                setEngine(typeof version === 'string' ? version : undefined)
            }
            client
              .call<{ version?: unknown }>('engine::health::check', {})
              .then(
                (health) => show(health.version),
                () => show(),
              )
          })
        })
        .catch(() => {
          if (!live) return
          retry = window.setTimeout(
            () => connect(attempt + 1),
            Math.min(1000 * 2 ** attempt, 30_000),
          )
        })
    }
    readAde()
    connect(0)
    return () => {
      live = false
      window.clearTimeout(retry)
      off?.()
    }
  }, [enabled])

  return { devPage: enabled && import.meta.env.DEV, ade, engine }
}

/** The tab's icon for the build that runs. */
export function useStageIcon(versions: RunningVersions): void {
  const icon = stageIcon(releaseStage(versions))
  useEffect(() => {
    const link = document.querySelector<HTMLLinkElement>('link[rel="icon"]')
    if (link) link.href = new URL(icon, document.baseURI).href
  }, [icon])
}
