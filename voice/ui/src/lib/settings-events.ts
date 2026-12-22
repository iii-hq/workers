/**
 * `useSettingsChanged(host, onChange)` calls `onChange` whenever the worker
 * announces `voice::on-settings-changed`, received through `host.iii.on` +
 * `host.iii.observe` like the model progress, so an open page follows a
 * change made anywhere else.
 */

import type { Host } from '@iii-dev/console-ui'
import { useEffect, useId, useRef } from 'react'

const CHANGED_FN = 'iii::voice-ui::settings-changed'

export function useSettingsChanged(host: Host, onChange: () => void, enabled = true): void {
  const instance = useId().replace(/[^a-zA-Z0-9]/g, '')
  const latest = useRef(onChange)
  latest.current = onChange

  useEffect(() => {
    if (!enabled) return
    const localFn = `${CHANGED_FN}::${instance}`
    const reload = () => latest.current()
    const offHandler = host.iii.on<{ version: number }>(localFn, reload)
    // Notifications are best effort. Re-read after reconnect and periodically
    // while visible so a missed event cannot leave this page stale indefinitely.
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
    const timer = window.setInterval(visible, 60_000)
    window.addEventListener('online', visible)
    document.addEventListener('visibilitychange', visible)
    let offObserver: (() => void) | null = null
    try {
      offObserver = host.iii.observe('voice::on-settings-changed', `${localFn}::${host.iii.browserId}`)
    } catch {
      offObserver = null
    }
    return () => {
      window.clearInterval(timer)
      window.removeEventListener('online', visible)
      document.removeEventListener('visibilitychange', visible)
      offConnection()
      offObserver?.()
      offHandler()
    }
  }, [host, instance, enabled])
}
