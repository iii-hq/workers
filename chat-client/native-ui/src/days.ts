/** Which day a message is of, and its name. The script has no zones: the worker says. */
import { createSignal, iii } from '@iii-dev/native-ui'
import { call, type Day } from './api'

const [days, setDays] = createSignal<readonly Day[]>([])

/** Undefined until it was asked for. */
export const dayOf = (at: number): Day | undefined => days().find((d) => at >= d.from && at < d.to)

/** The day that was today when they were asked for: from its end on all have other names. */
let ends = 0
let asking = false

/** Asks for the days of these moments that are not known yet, and for all once it is another day. */
export async function askDays(moments: readonly number[]): Promise<void> {
  const now = Date.now()
  const known = now < ends
  if (asking || (known && moments.every((at) => dayOf(at)))) return
  asking = true
  try {
    const at = [now, ...days().map((d) => d.from), ...moments.filter((at) => !dayOf(at))]
    const found = await call<{ days: Day[] }>('when::days', { at, zone: iii.env.timeZone })
    ends = found.days.find((d) => now >= d.from && now < d.to)?.to ?? 0
    setDays(found.days)
  } catch {
    // Without them the messages stand under no day; the next one that comes asks again.
  } finally {
    asking = false
  }
}

/** False also when nobody said yet which day it is. */
export const isToday = (at: number) => {
  const today = dayOf(Date.now())
  return !!today && at >= today.from && at < today.to
}

/** Of a day before today. */
export const past = (at: number) => {
  const day = dayOf(at)
  return !!day && day.to < ends
}
