import { useCallback, useLayoutEffect, useState } from 'react'
import {
  handlingFailure,
  reloadIfStale,
  reloadToRetry,
} from '@/lib/reload-on-stale-chunk'

export interface LateCode<Module> {
  /** Undefined until the code is here. */
  module: Module | undefined
  failed: boolean
  retry: () => void
}

/**
 * Code that loads when it is first needed. Kept in state rather than behind
 * `React.lazy`: Suspense shows its fallback once even for code that is already
 * here, and holds what comes next back for up to 300 ms after a fallback. This
 * way a screen renders as soon as its code arrives, or at once if a preload
 * got it first.
 */
export function lateCode<Module extends object>(load: () => Promise<Module>) {
  let loaded: Module | undefined

  async function read(): Promise<Module> {
    loaded ??= await handlingFailure(load)
    return loaded
  }

  function useCode(): LateCode<Module> {
    const [module, setModule] = useState(() => loaded)
    const [failed, setFailed] = useState(false)
    // A layout effect: the request leaves before the browser paints.
    useLayoutEffect(() => {
      if (module || failed) return
      let current = true
      read().then(
        (code) => {
          if (current) setModule(code)
        },
        async () => {
          await reloadIfStale()
          if (current) setFailed(true)
        },
      )
      return () => {
        current = false
      }
    }, [module, failed])
    const retry = useCallback(() => {
      read().then((code) => {
        setModule(code)
        setFailed(false)
      }, reloadToRetry)
    }, [])
    return { module: module ?? loaded, failed, retry }
  }

  /** Get the code ahead of its use. Never rejects: a failure is reported, and
   *  reloads a tab from before an update, only once the code is needed. */
  async function preload(): Promise<void> {
    await read().catch(() => undefined)
  }

  return { useCode, preload }
}
