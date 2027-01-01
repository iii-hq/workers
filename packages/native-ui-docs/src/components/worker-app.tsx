'use client'

import { type CallHandler, NativeUiPreview, type ObserverHandler } from '@iii-dev/native-ui-web'
import { useEffect, useRef, useState } from 'react'
import { workerApp, workerSim } from '@/lib/workers'

/** One thing that went between an app and its worker (showcase/stage.ts). */
export interface Wire {
  kind: 'call' | 'event'
  fn: string
  payload: unknown
  result?: unknown
  error?: string
}

export interface Act {
  label: string
  run: () => unknown
  reopens?: boolean
}

interface Sim {
  stage: {
    now: number
    options: { env?: Record<string, unknown>; storage?: Record<string, never> }
    calls: Record<string, CallHandler>
    observers: Record<string, ObserverHandler>
    onWire: (wire: Wire) => void
  }
  acts: Act[]
  beat?: { every: number; run: () => unknown }
}

/**
 * A worker's own native-ui app, over the worker's test world, both in this page. `onWire` hears each call and
 * event; `onReady` gets what a visitor can make happen.
 */
export function WorkerApp({
  id,
  windowClass = 'compact',
  onWire,
  onReady,
}: {
  id: string
  windowClass?: 'compact' | 'wide'
  onWire?: (wire: Wire) => void
  onReady?: (acts: Act[]) => void
}) {
  const [sim, setSim] = useState<Sim | null>(null)
  const [failed, setFailed] = useState(false)
  const [opened, setOpened] = useState(0)
  const wire = useRef(onWire)
  wire.current = onWire
  const ready = useRef(onReady)
  ready.current = onReady

  useEffect(() => {
    let live = true
    let timer: ReturnType<typeof setInterval> | undefined
    setSim(null)
    setFailed(false)
    import(/* webpackIgnore: true */ /* turbopackIgnore: true */ workerSim(id))
      .then((m: { start: () => Promise<Sim> }) => m.start())
      .then((s) => {
        if (!live) return
        s.stage.onWire = (w) => wire.current?.(w)
        setSim(s)
        ready.current?.(
          s.acts.map((a) => ({
            ...a,
            run: async () => {
              await a.run()
              if (a.reopens) setOpened((n) => n + 1)
            },
          })),
        )
        const beat = s.beat
        if (beat) timer = setInterval(() => document.visibilityState === 'visible' && beat.run(), beat.every)
      })
      .catch(() => live && setFailed(true))
    return () => {
      live = false
      clearInterval(timer)
    }
  }, [id])

  if (failed) return <p className="app-failed">This app didn’t load. Reload the page to try again.</p>
  if (!sim) return <div className="app-wait" aria-hidden />
  const { env, storage } = sim.stage.options
  return (
    <NativeUiPreview
      key={opened}
      src={workerApp(id)}
      ns={id}
      now={sim.stage.now}
      windowClass={windowClass}
      env={typeof env?.timeZone === 'string' ? { timeZone: env.timeZone } : undefined}
      storage={storage}
      calls={sim.stage.calls}
      observers={sim.stage.observers}
      hostOptions={{ ownPages: true }}
      style={{ height: '100%' }}
    />
  )
}
