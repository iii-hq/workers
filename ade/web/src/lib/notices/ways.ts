import { z } from 'zod'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'
import { isTimeOfDay } from './phone'

export const NOT_SAVED = 'This was not saved. Try again in a moment.'

const way = z.object({
  function_id: z.string().min(1),
  worker: z.string(),
  namespace: z.string(),
  name: z.string().min(1),
  titles: z.boolean().default(false),
  /** It shows words of its own only: there are no titles to ask about. */
  fixed_words: z.boolean().default(false),
  since_ms: z.number().default(0),
})
export type Way = z.infer<typeof way>

const quiet = z.object({
  from: z.string().refine(isTimeOfDay),
  to: z.string().refine(isTimeOfDay),
  time_zone: z.string(),
  but: z.array(z.string()).default([]),
})
export type Quiet = z.infer<typeof quiet>

const answer = z.object({
  offered: z.array(way),
  on: way.optional(),
  quiet: quiet.optional(),
  sent: z.enum(['sent', 'refused', 'unknown']).optional(),
})
export type Ways = z.infer<typeof answer>

const change = z.object({
  before: way.optional(),
  now: way.optional(),
  why: z.literal('other-worker').optional(),
})
export type WaysChange = z.infer<typeof change>

// A different worker can take over the same function. It inherits no consent.
export function sameWay(a: Way, b: Way | undefined): boolean {
  return (
    a.function_id === b?.function_id &&
    a.worker === b.worker &&
    a.namespace === b.namespace
  )
}

export function sameActivation(a: Way, b: Way | undefined): boolean {
  return sameWay(a, b) && a.since_ms === b?.since_ms
}

async function ask(
  operation: 'list' | 'set' | 'test' | 'quiet',
  payload: Record<string, unknown>,
) {
  const client = await getIiiClient()
  return answer.parse(
    await client.call(`notifications::ways::${operation}`, payload),
  )
}

export const listWays = () => ask('list', {})
export const testWay = () => ask('test', {})
export const setQuiet = (hours?: Quiet) =>
  ask('quiet', hours ? { quiet: hours } : {})

/** With its worker: another one may answer under the same function by now. */
const named = ({ function_id, worker }: Way) => ({
  on: true,
  function_id,
  worker,
})

export const setTitles = (on: Way, titles: boolean) =>
  ask('set', { ...named(on), titles })

// The switch event can arrive before the first message has an answer.
// Once we have that answer, only this exact activation belongs to this tab.
let switchingOn: Way | undefined
let switchedOn: Way | undefined

export async function setWay(next?: Way): Promise<Ways> {
  switchingOn = next
  switchedOn = undefined
  try {
    const result = await ask('set', next ? named(next) : { on: false })
    if (next && sameWay(next, result.on)) switchedOn = result.on
    return result
  } finally {
    switchingOn = undefined
  }
}

export function isOwnActivation(now: Way): boolean {
  return sameWay(now, switchingOn) || sameActivation(now, switchedOn)
}

export function onWaysChanged(listener: (event: WaysChange) => void) {
  let stopped = false
  let dispose = () => {}
  void subscribeObserved('notifications::on-ways-changed', {}, (payload) => {
    if (stopped) return
    const event = change.safeParse(payload)
    if (event.success && (event.data.before || event.data.now))
      listener(event.data)
  })
    .then((off) => {
      if (stopped) off()
      else dispose = off
    })
    .catch(() => {})
  return () => {
    stopped = true
    dispose()
  }
}
