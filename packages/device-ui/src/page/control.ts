import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { type Device, type DeviceApi, fnId, ON_ACTIVITY, type TouchPoint } from '../lib/api'
import type { InputQueue } from './live'

/** The longest the worker lets control last without a word. */
const HOLD_SECONDS = 60
const RENEW_MS = 20_000
/** An agent counts as at work this long after its last call. */
const AT_WORK_MS = 10_000

export type ControlState = 'free' | 'mine' | 'theirs'

const THEIRS = 'Somebody else has control of this device'

/**
 * Who has control of the device on screen, and this window's part in it.
 * Pressing "Take control" keeps it for as long as the page shows the
 * device. Just touching takes it too, from nobody else, and only until a
 * minute after the last touch: one tap must not lock an agent out for the
 * afternoon.
 */
export function useControl(
  api: DeviceApi,
  device: Device,
  input: InputQueue | null,
  onError: (message: string) => void,
) {
  const { udid } = device
  const state: ControlState = !device.control ? 'free' : device.control.yours ? 'mine' : 'theirs'
  const [kept, setKept] = useState(false)
  /** When this window was last given control; 0 when it has none. */
  const given = useRef(0)
  /** One question at a time: giving back must not overtake taking. */
  const asking = useRef<Promise<unknown>>(Promise.resolve())
  const live = useRef({ state, onError })
  live.current = { state, onError }

  /** Whether this window has control afterwards. */
  const ask = useCallback(
    (seconds: number, ifFree = false) => {
      const answer = asking.current.then(async () => {
        given.current = 0
        const control = await api.control(udid, seconds, ifFree)
        if (control?.yours) given.current = Date.now()
        return control?.yours === true
      })
      asking.current = answer.catch(() => {})
      return answer
    },
    [api, udid],
  )

  // It ended, or somebody took it: the next touch asks again, and nothing takes
  // it back by itself. "Free" right after taking it is only an older answer.
  const before = useRef(state)
  useEffect(() => {
    if (state !== 'mine') given.current = 0
    if (state === 'theirs' || (state === 'free' && before.current === 'mine')) setKept(false)
    before.current = state
  }, [state])

  useEffect(() => {
    if (!kept) return
    const timer = window.setInterval(() => {
      // Nobody looks: it ends by itself, and an agent can go on.
      if (document.hidden) return
      ask(HOLD_SECONDS, true).catch((err) => live.current.onError(errorMessage(err)))
    }, RENEW_MS)
    return () => window.clearInterval(timer)
  }, [kept, ask])

  // Leaving the device gives it back at once.
  const touched = useRef(false)
  useEffect(
    () => () => {
      if (touched.current) ask(0).catch(() => {})
    },
    [ask],
  )

  const take = async () => {
    touched.current = true
    await ask(HOLD_SECONDS)
    setKept(true)
  }
  const giveBack = async () => {
    setKept(false)
    await ask(0)
  }

  /** The person's input, which takes control first and stops at somebody else's. */
  const driven = useMemo<InputQueue | null>(() => {
    if (!input) return null
    let last = 0
    const mayDrive = () => {
      if (live.current.state === 'theirs') {
        live.current.onError(THEIRS)
        return false
      }
      const now = Date.now()
      const has = now - given.current < HOLD_SECONDS * 1000
      // Asked for already, and the answer is on its way.
      if (has ? now - given.current < RENEW_MS : now - last < 1000) return true
      last = now
      touched.current = true
      const renew = async () => {
        if (!(await ask(HOLD_SECONDS, true))) live.current.onError(THEIRS)
      }
      // The first touch waits for control. Renewing it holds no touch up.
      if (has) renew().catch((err) => live.current.onError(errorMessage(err)))
      else input.run(renew)
      return true
    }
    let refused = false
    return {
      touch(point: TouchPoint) {
        if (point.phase === 'down') refused = !mayDrive()
        if (!refused) input.touch(point)
      },
      run(job) {
        if (mayDrive()) input.run(job)
      },
    }
  }, [input, ask])

  return { state, kept, driven, take, giveBack }
}

/** Whether an agent drove this device in the last seconds. */
export function useAgentAtWork(host: Host, { worker, tenant }: DeviceApi, udid: string) {
  const [atWork, setAtWork] = useState(false)
  const instance = useId().replace(/[^a-zA-Z0-9]/g, '')
  useEffect(() => {
    let timer = 0
    const handler = `iii::device-ui::at-work::${instance}`
    const offs: Array<() => void> = []
    try {
      offs.push(
        host.iii.on(handler, (payload: unknown) => {
          if ((payload as { by_a_chat?: unknown } | null)?.by_a_chat !== true) return
          setAtWork(true)
          window.clearTimeout(timer)
          timer = window.setTimeout(() => setAtWork(false), AT_WORK_MS)
        }),
      )
      offs.push(
        host.iii.observe(
          {
            function_id: fnId(worker, ON_ACTIVITY),
            filters: { 'input.tenant': { $eq: tenant }, 'input.udid': { $eq: udid } },
          },
          `${handler}::${host.iii.browserId}`,
        ),
      )
    } catch (err) {
      console.warn('[device-ui] activity observer failed', err)
    }
    return () => {
      window.clearTimeout(timer)
      setAtWork(false)
      for (const off of offs) off()
    }
  }, [host, worker, tenant, udid, instance])
  return atWork
}
