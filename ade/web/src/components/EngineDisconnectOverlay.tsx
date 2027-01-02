import { useEffect, useRef, useState } from 'react'
import { EngineOverlayCard } from '@/components/engine/EngineOverlayCard'
import {
  engineDialogOpen,
  engineUi,
  useEngineUi,
} from '@/components/engine/engine-ui'
import { Button } from '@/components/shadcn/button'
import { EngineText, engineDisplay } from '@/components/workspace/EngineAddress'
import { engineAddress } from '@/components/workspace/EngineIndicator'
import { getDefaultBackend } from '@/lib/backend'
import {
  getSwitchState,
  subscribeSwitch,
  useEngineSwitch,
} from '@/lib/engine-switch'
import {
  type EngineConnectionInfo,
  getIiiClient,
  type IIIConnectionState,
  type IiiClient,
} from '@/lib/iii-client'
import { reloadReady } from '@/lib/reload-hold'

/** A drop shorter than this heals on its own: no overlay, no reload. */
export const ENGINE_LOST_GRACE_MS = 1_000
/** How long "Engine is back" shows before the page reloads. */
export const ENGINE_BACK_RELOAD_MS = 700
/** A probe that has not answered in this long counts as a miss. */
export const ENGINE_PROBE_TIMEOUT_MS = 5_000
/** Wait between probes while the socket is open but the engine is silent. */
export const ENGINE_PROBE_RETRY_MS = 2_000
/** Wait before asking for the client again after a failed bootstrap. */
export const ENGINE_CLIENT_RETRY_MS = 2_000

/**
 * A call only the engine answers. An open socket is not proof: the ADE
 * worker's `/ws` proxy accepts the browser's socket before it dials the
 * engine, so with the worker up and the engine down every retry opens,
 * reports `connected`, and closes again. Reloading on that would loop.
 */
const PROBE_FUNCTION = 'engine::workers::list'

type Phase = 'connected' | 'lost' | 'back'

/**
 * The engine went away after the ADE had it: cover the workspace, wait for
 * the engine, and reload once it answers again, so every page, worker and
 * observer comes back from the engine as it is now. The boot-time case (the
 * ADE opened with no engine) stays with `ConnectionNotice`.
 */
export function EngineDisconnectOverlay({
  enabled = getDefaultBackend().id === 'real',
  reload = () => window.location.reload(),
}: {
  enabled?: boolean
  /** Test seam. */
  reload?: () => void
}) {
  const [phase, setPhase] = useState<Phase>('connected')
  const [info, setInfo] = useState<EngineConnectionInfo | null>(null)
  const [offline, setOffline] = useState(false)
  const reloadRef = useRef(reload)
  reloadRef.current = reload

  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    let off: (() => void) | undefined
    let client: IiiClient | undefined
    let hasConnected = false
    let lost = false
    let state: IIIConnectionState = 'connecting'
    let graceTimer: number | undefined
    let probeTimer: number | undefined
    let reloadTimer: number | undefined
    let clientTimer: number | undefined
    let probing = false
    // The engine answered during this outage: no more probes until the next.
    let recovered = false

    // A switch owns navigation: its own reload goes to the new engine.
    const switching = () => getSwitchState().phase !== 'idle'
    const reloadSoon = () => {
      window.clearTimeout(reloadTimer)
      if (switching()) return
      const timer = window.setTimeout(async () => {
        await reloadReady()
        // The engine may have gone and come back meanwhile.
        if (timer !== reloadTimer) return
        if (!cancelled && recovered && !switching()) reloadRef.current()
      }, ENGINE_BACK_RELOAD_MS)
      reloadTimer = timer
    }
    const offSwitch = subscribeSwitch(() => {
      if (switching()) window.clearTimeout(reloadTimer)
    })

    const probe = () => {
      if (cancelled || !client || probing || !lost || recovered) return
      probing = true
      void client
        .call(PROBE_FUNCTION, {}, { timeoutMs: ENGINE_PROBE_TIMEOUT_MS })
        .then(
          () => {
            probing = false
            if (cancelled || !lost || recovered) return
            recovered = true
            window.clearTimeout(probeTimer)
            setPhase('back')
            reloadSoon()
          },
          () => {
            probing = false
            if (cancelled || !lost || recovered || state !== 'connected') {
              return
            }
            window.clearTimeout(probeTimer)
            probeTimer = window.setTimeout(probe, ENGINE_PROBE_RETRY_MS)
          },
        )
    }

    // `connected` is the socket to the ADE opening, not the engine
    // answering: the ADE's proxy accepts the browser before it dials. So the
    // engine counts as reached only once a call through it has answered;
    // until then an outage is the boot notice's to tell.
    let confirming = false
    const confirmReached = () => {
      if (hasConnected || confirming || !client) return
      confirming = true
      void client
        .call(PROBE_FUNCTION, {}, { timeoutMs: ENGINE_PROBE_TIMEOUT_MS })
        .then(
          () => {
            if (!cancelled) hasConnected = true
          },
          () => undefined,
        )
        .finally(() => {
          confirming = false
        })
    }

    const onState = (next: IIIConnectionState) => {
      state = next
      if (next === 'connected') {
        window.clearTimeout(graceTimer)
        graceTimer = undefined
        if (lost) probe()
        else confirmReached()
        return
      }
      // Gone again after it came back: a fresh outage, a fresh recovery.
      if (lost) {
        if (recovered) {
          recovered = false
          window.clearTimeout(reloadTimer)
          setPhase('lost')
        }
        return
      }
      // Never connected yet: the boot notice speaks for this.
      if (!hasConnected || graceTimer !== undefined) return
      graceTimer = window.setTimeout(() => {
        graceTimer = undefined
        if (cancelled || state === 'connected') return
        lost = true
        setPhase('lost')
      }, ENGINE_LOST_GRACE_MS)
    }

    const attach = () => {
      void getIiiClient()
        .then((c) => {
          if (cancelled) return
          client = c
          setInfo(c.connection)
          off = c.addConnectionStateListener(onState)
        })
        .catch(() => {
          // Bootstrap failure: ConnectionNotice shows it. Keep asking, so a
          // client that comes up later is still watched.
          if (cancelled) return
          clientTimer = window.setTimeout(attach, ENGINE_CLIENT_RETRY_MS)
        })
    }
    attach()

    const updateOnline = () => setOffline(navigator.onLine === false)
    updateOnline()
    window.addEventListener('online', updateOnline)
    window.addEventListener('offline', updateOnline)
    return () => {
      cancelled = true
      off?.()
      offSwitch()
      window.clearTimeout(clientTimer)
      window.clearTimeout(graceTimer)
      window.clearTimeout(probeTimer)
      window.clearTimeout(reloadTimer)
      window.removeEventListener('online', updateOnline)
      window.removeEventListener('offline', updateOnline)
    }
  }, [enabled])

  const ui = useEngineUi()
  const switching = useEngineSwitch().phase !== 'idle'
  // An engine dialog opened from here, or a switch under way, has the
  // window: the card steps aside (the dialog is modal) and comes back.
  if (!enabled || phase === 'connected' || switching || engineDialogOpen(ui)) {
    return null
  }

  const address = info ? engineAddress(info) : null
  const display = address ? engineDisplay(address) : null
  const name = info?.saved
    ? info.saved.name
    : display
      ? `${display.name}${display.port ? ` · ${display.port}` : ''}`
      : 'the engine'
  const back = phase === 'back'
  return (
    <EngineOverlayCard
      overlay={phase}
      // The grey orbit while waiting, a green check once the engine answers.
      activity={back ? 'finished' : 'pending'}
      urgent={!back}
      title={back ? 'Engine is back' : 'Engine disconnected'}
      detail={
        back ? (
          'Reloading the ADE.'
        ) : (
          <EngineText
            nested={false}
            text={
              offline
                ? `You are offline, so the ADE can't reach ${name}. It reloads on its own once the engine answers again.`
                : `The ADE lost ${name}. It reloads on its own once the engine is running again.`
            }
            address={address}
          />
        )
      }
    >
      {back ? null : (
        <Button type="button" variant="secondary" onClick={engineUi.openList}>
          Switch engine
        </Button>
      )}
      {/* Kept once the engine is back too: unsaved edits raise the
          browser's leave prompt, and a person who cancels it reloads
          from here when ready. */}
      <Button
        type="button"
        variant="secondary"
        onClick={() => reloadRef.current()}
      >
        Reload now
      </Button>
    </EngineOverlayCard>
  )
}
