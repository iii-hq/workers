/**
 * `useSettingsChanged(host, onChange)` calls `onChange` whenever the worker
 * announces `voice::on-settings-changed`, received through `host.iii.on` +
 * `host.iii.observe` like the model progress, so an open page follows a
 * change made anywhere else. Returns true if observer setup threw.
 */

import type { Host } from '@iii-dev/console-ui'
import { useEffect, useId, useRef, useState } from 'react'

const CHANGED_FN = 'iii::voice-ui::settings-changed'

export function useSettingsChanged(host: Host, onChange: () => void, enabled = true): boolean {
  const [unavailable, setUnavailable] = useState(false)
  const instance = useId().replace(/[^a-zA-Z0-9]/g, '')
  const latest = useRef(onChange)
  latest.current = onChange

  useEffect(() => {
    const localFn = `${CHANGED_FN}::${instance}`
    const reload = () => latest.current()
    // Catch up when the tab returns or the connection recovers.
    const visible = () => {
      if (document.visibilityState === 'visible') reload()
    }
    // The SDK delivers the initial state synchronously. The caller already
    // loads on mount, so only subsequent connections need a refresh.
    let subscribing = true
    const offConnection = host.iii.addConnectionStateListener((state) => {
      if (!subscribing && state === 'connected') reload()
    })
    subscribing = false
    window.addEventListener('online', visible)
    document.addEventListener('visibilitychange', visible)
    let offHandler: (() => void) | null = null
    let offObserver: (() => void) | null = null
    // Even hidden rows need a way back after chat controls are enabled.
    // Keep the browser lifecycle listeners but skip the engine observer.
    try {
      if (enabled) {
        offHandler = host.iii.on<{ version: number }>(localFn, reload)
        offObserver = host.iii.observe('voice::on-settings-changed', `${localFn}::${host.iii.browserId}`)
      }
      setUnavailable(false)
    } catch {
      setUnavailable(true)
    }
    return () => {
      window.removeEventListener('online', visible)
      document.removeEventListener('visibilitychange', visible)
      offConnection()
      offObserver?.()
      offHandler?.()
    }
  }, [host, instance, enabled])
  return enabled && unavailable
}
