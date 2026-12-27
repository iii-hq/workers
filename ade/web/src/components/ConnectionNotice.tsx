import { useEffect, useState } from 'react'
import { engineUi } from '@/components/engine/engine-ui'
import { Button } from '@/components/shadcn/button'
import { FloatingNotice } from '@/components/ui/FloatingNotice'
import { getDefaultBackend } from '@/lib/backend'
import { getIiiClient, type IIIConnectionState } from '@/lib/iii-client'

export const CONNECTION_NOTICE_TIMEOUT_MS = 10_000

/**
 * Independent of worker presence: a failed probe must not look connected.
 * This speaks for the engine until the ADE first reaches it; a drop after
 * that belongs to `EngineDisconnectOverlay`, which reloads on its return.
 */
export function ConnectionNotice({
  enabled = getDefaultBackend().id === 'real',
}: {
  enabled?: boolean
}) {
  const [connection, setConnection] = useState<IIIConnectionState>('connecting')
  const [offline, setOffline] = useState(
    () => typeof navigator !== 'undefined' && navigator.onLine === false,
  )
  const [slow, setSlow] = useState(false)
  const [hasConnected, setHasConnected] = useState(false)

  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    let off: (() => void) | undefined
    void getIiiClient()
      .then((client) => {
        if (!cancelled) off = client.addConnectionStateListener(setConnection)
      })
      .catch(() => {
        if (!cancelled) setConnection('failed')
      })
    const updateOnline = () =>
      setOffline(typeof navigator !== 'undefined' && navigator.onLine === false)
    window.addEventListener('online', updateOnline)
    window.addEventListener('offline', updateOnline)
    return () => {
      cancelled = true
      off?.()
      window.removeEventListener('online', updateOnline)
      window.removeEventListener('offline', updateOnline)
    }
  }, [enabled])

  const connected = connection === 'connected'
  useEffect(() => {
    if (connected) setHasConnected(true)
  }, [connected])
  useEffect(() => {
    if (!enabled || connected) {
      setSlow(false)
      return
    }
    // Do not reset on connecting -> reconnecting: repeated attempts must
    // not leave the user with an indefinite spinner.
    const timer = window.setTimeout(
      () => setSlow(true),
      CONNECTION_NOTICE_TIMEOUT_MS,
    )
    return () => window.clearTimeout(timer)
  }, [enabled, connected])

  if (!enabled || (connected && !offline)) return null
  if (hasConnected && !connected) return null
  const failed = offline || slow || connection === 'failed'
  const title = offline
    ? 'You are offline'
    : failed
      ? 'Unable to connect'
      : connection === 'connecting'
        ? 'Connecting…'
        : 'Connection lost. Reconnecting…'
  const detail = offline
    ? 'Check your internet connection. Chats cannot sync while you are offline.'
    : failed
      ? 'The server is not responding. Check your connection and that the server is running.'
      : 'Waiting for the server. Chats may not be up to date.'

  // Never a band in the flow: every boot passes through "Connecting…", and a
  // band that comes and goes with it dropped the whole workspace 70px and back.
  return (
    <FloatingNotice
      urgent={failed}
      actions={
        <>
          {/* The engine list stays reachable while no engine answers. */}
          <Button type="button" variant="secondary" onClick={engineUi.openList}>
            Switch engine
          </Button>
          <Button
            type="button"
            variant="secondary"
            onClick={() => window.location.reload()}
          >
            Reload app
          </Button>
        </>
      }
    >
      {/* On a phone the buttons go below the words, not beside them. */}
      <div className="min-w-0 grow basis-56">
        <p className="font-medium">{title}</p>
        <p className="text-ink-faint">{detail}</p>
      </div>
    </FloatingNotice>
  )
}
