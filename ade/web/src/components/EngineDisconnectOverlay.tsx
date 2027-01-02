import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { EngineOverlayCard } from '@/components/engine/EngineOverlayCard'
import {
  engineDialogOpen,
  engineUi,
  useEngineUi,
} from '@/components/engine/engine-ui'
import { Button } from '@/components/shadcn/button'
import {
  engineAddress,
  engineDisplay,
} from '@/components/workspace/EngineIndicator'
import { getDefaultBackend } from '@/lib/backend'
import {
  adeWorkerIds,
  engineReturned,
  hasUnsavedWork,
  nothingRestarted,
  setConnectionGone,
} from '@/lib/engine-return'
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
/** The page looks at the clock this often, and slept when it skipped so much. */
export const ENGINE_TICK_MS = 5_000
export const ENGINE_SLEPT_MS = 90_000
/** Wait before asking for the client again after a failed bootstrap. */
export const ENGINE_CLIENT_RETRY_MS = 2_000

/**
 * A call only the engine answers, and whose answer says whether it is the
 * same one as before (`nothingRestarted`). An open socket is not proof: the ADE
 * worker's `/ws` proxy accepts the browser's socket before it dials the
 * engine, so with the worker up and the engine down every retry opens,
 * reports `connected`, and closes again. Reloading on that would loop.
 */
const PROBE_FUNCTION = 'engine::workers::list'

type Phase = 'connected' | 'lost' | 'back'

/**
 * The engine went away after the ADE had it: say so, and wait for the engine.
 * What is there can still be read meanwhile, and calls fail at once
 * (`setConnectionGone`). When only the connection was gone (a network change, a laptop
 * that slept), the page stays and reads again what it may have missed
 * (`onEngineReturned`). When the engine or the ADE was started anew, or that
 * is not certain, it reloads, so every page, worker and observer comes back
 * from the engine as it is now. The boot-time case (the ADE opened with no
 * engine) stays with `ConnectionNotice`.
 */
export function EngineDisconnectOverlay({
  enabled = getDefaultBackend().id === 'real',
  reload = () => window.location.reload(),
}: {
  enabled?: boolean
  /** Test seam. */
  reload?: () => void
}) {
  const [phase, showPhase] = useState<Phase>('connected')
  const [info, setInfo] = useState<EngineConnectionInfo | null>(null)
  const [offline, setOffline] = useState(false)
  const reloadRef = useRef(reload)
  reloadRef.current = reload

  useEffect(() => {
    if (!enabled) return
    const setPhase = (next: Phase) => {
      setConnectionGone(next === 'lost')
      showPhase(next)
    }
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
    /** Which question counts: one that went with its socket gets no answer. */
    let asked = 0
    // The engine answered during this outage: no more probes until the next.
    let recovered = false
    /** The ADE's workers when the engine last answered. */
    let known: ReadonlySet<string> = new Set()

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

    // The files of a saved engine's page come from the ADE that serves this
    // origin, which that engine's list says nothing about.
    const canStay = (now: ReadonlySet<string>) =>
      client?.connection.saved === undefined && nothingRestarted(known, now)

    // After a night asleep a drop looks as short as any: the browser hears of
    // the lost socket only when it wakes. But the clock went on without this
    // page. A hidden tab's timers run once a minute, so that is not sleep.
    let tick = Date.now()
    let slept = false
    const look = () => {
      const now = Date.now()
      if (now - tick > ENGINE_SLEPT_MS) slept = true
      tick = now
    }
    const ticking = window.setInterval(look, ENGINE_TICK_MS)
    const justSlept = () => {
      look()
      const answer = slept
      // Told once: the next blink is one.
      slept = false
      return answer
    }

    // A drop shorter than the grace: nothing is covered and nobody asked.
    // The page only reads again, as soon as the engine answers.
    const readAgain = () => {
      const mine = ++asked
      if (justSlept()) {
        setConnectionGone(true)
        lost = true
        recovered = false
        probe()
        return
      }
      void client
        ?.call(PROBE_FUNCTION, {}, { timeoutMs: ENGINE_PROBE_TIMEOUT_MS })
        .then(
          (answer) => {
            if (cancelled || mine !== asked || lost) return
            const now = adeWorkerIds(answer)
            const restarted =
              client?.connection.saved === undefined &&
              known.size > 0 &&
              ![...known].some((id) => now.has(id))
            if (restarted) {
              lost = true
              recovered = true
              setPhase('back')
              reloadSoon()
              return
            }
            // With a second ADE it may still be this page's that is new: the
            // next long break has to see that.
            if (known.size === 0 || nothingRestarted(known, now)) known = now
            engineReturned(true)
          },
          () => {
            if (cancelled || mine !== asked || lost) return
            probeTimer = window.setTimeout(readAgain, ENGINE_PROBE_RETRY_MS)
          },
        )
    }

    const probe = () => {
      if (cancelled || !client || probing || !lost || recovered) return
      probing = true
      const mine = ++asked
      void client
        .call(
          PROBE_FUNCTION,
          {},
          { timeoutMs: ENGINE_PROBE_TIMEOUT_MS, evenIfGone: true },
        )
        .then(
          (answer) => {
            if (mine !== asked) return
            probing = false
            if (cancelled || !lost || recovered) return
            window.clearTimeout(probeTimer)
            const now = adeWorkerIds(answer)
            // With unsaved work the browser asks before it reloads.
            if (canStay(now) && !hasUnsavedWork()) {
              lost = false
              known = now
              // A sleep that ended with this loss is over: the next blink is one.
              justSlept()
              setPhase('connected')
              engineReturned()
              return
            }
            recovered = true
            // What was written in the break is saved before the page goes.
            setPhase('back')
            reloadSoon()
          },
          () => {
            if (mine !== asked) return
            probing = false
            if (cancelled || !lost || recovered || state !== 'connected') {
              return
            }
            // Not covered yet when the computer slept until just now.
            setPhase('lost')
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
          (answer) => {
            if (cancelled) return
            hasConnected = true
            known = adeWorkerIds(answer)
          },
          () => undefined,
        )
        .finally(() => {
          confirming = false
        })
    }

    const onState = (next: IIIConnectionState) => {
      window.clearTimeout(probeTimer)
      state = next
      if (next === 'connected') {
        window.clearTimeout(graceTimer)
        graceTimer = undefined
        if (lost) probe()
        else if (hasConnected) readAgain()
        else confirmReached()
        return
      }
      asked++
      probing = false
      // Gone again after it came back: a fresh outage, a fresh recovery.
      if (lost) {
        recovered = false
        window.clearTimeout(reloadTimer)
        // Also after a sleep that ended just now, when nothing was covered so far.
        setPhase('lost')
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
          off = c.addSocketStateListener(onState)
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
      setConnectionGone(false)
      window.clearInterval(ticking)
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

  const name = info?.saved
    ? info.saved.name
    : info
      ? (() => {
          const display = engineDisplay(engineAddress(info))
          return `${display.name}${display.port ? ` · ${display.port}` : ''}`
        })()
      : 'the engine'
  const reloadNow = (
    <Button
      type="button"
      variant="secondary"
      onClick={() => reloadRef.current()}
    >
      Reload now
    </Button>
  )
  if (phase === 'back')
    return (
      <EngineOverlayCard
        overlay={phase}
        activity="finished"
        title="Engine is back"
        detail="Reloading the ADE."
      >
        {/* Unsaved edits raise the browser's leave prompt, and a person who
            cancels it reloads from here when ready. */}
        {reloadNow}
      </EngineOverlayCard>
    )
  // Like `ConnectionNotice`, which speaks until the engine was first reached,
  // but over the dialogs, which may be open too. No "Reload" here: it would
  // take what was written since with it.
  return createPortal(
    <div className="pointer-events-none fixed inset-x-0 top-0 z-[70] @container">
      <div
        data-engine-overlay={phase}
        role="alert"
        aria-live="assertive"
        className="pointer-events-auto absolute top-28 left-1/2 flex w-max max-w-[min(32rem,calc(100cqw-2rem))] -translate-x-1/2 items-center justify-between gap-3 rounded-lg bg-popover px-4 py-2 font-sans text-sm text-popover-foreground shadow-md ring-1 ring-popover-edge @xl:top-14 @xl:py-3"
      >
        <div className="min-w-0 flex-1">
          <p className="font-medium">
            {offline ? 'You are offline' : 'Connection lost. Reconnecting…'}
          </p>
          <p className="sr-only text-ink-faint @xl:not-sr-only">
            {`Nothing reaches ${name} right now. You can go on reading, and what you write stays in the message box.`}
          </p>
        </div>
        <Button type="button" variant="secondary" onClick={engineUi.openList}>
          Switch engine
        </Button>
      </div>
    </div>,
    document.body,
  )
}
