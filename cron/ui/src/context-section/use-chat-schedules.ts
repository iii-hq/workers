import type { ContextSectionObserver, ExtensionIii, ObserveSource } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { readReminderTimings, readSchedules, type Schedule, type Timing, viewerTimezone } from '../lib/schedules'

interface ChatSchedules {
  sessionId: string
  schedules: readonly Schedule[]
  /** When agents' reminders run, by their observer's id. */
  reminders: ReadonlyMap<string, Timing>
}

const NONE: readonly Schedule[] = []
const NO_TIMINGS: ReadonlyMap<string, Timing> = new Map()
let instances = 0

/**
 * The saved schedules whose prompts go to this chat and when its agent's
 * reminders run, live while the panel is in sight.
 */
export function useChatSchedules({
  iii,
  sessionId,
  active,
  isStreaming,
  observers,
}: {
  iii: ExtensionIii
  sessionId: string
  active: boolean
  isStreaming: boolean
  observers: readonly ContextSectionObserver[]
}): Omit<ChatSchedules, 'sessionId'> & { error: string | null; refresh: () => void; now: number } {
  const [handlerId] = useState(() => `iii::cron_ui_chat_schedules_${++instances}`)
  // What a read answers that is not made, because the panel is out of sight.
  const last = useRef<ChatSchedules | null>(null)
  // The ids of the schedules shown, as one text: the same ones are no change.
  const [watched, setWatched] = useState('')

  const sources: ObserveSource[] = active ? [{ function_id: 'cron::on-schedule-changed' }] : []
  // Only the runs of the schedules shown: any other's say nothing here.
  if (active && watched)
    sources.push({ function_id: 'cron::on-run', filters: { 'input.schedule_id': { $in: watched.split(' ') } } })

  const { data, error, refresh } = useWorkerLive<ChatSchedules | null>({
    iii,
    handlerId,
    sources,
    fetch: async () => {
      if (!active) return last.current
      const answer = await iii.call('cron::schedules::list', { viewer_timezone: viewerTimezone() })
      return {
        sessionId,
        schedules: readSchedules(answer).filter((schedule) => schedule.chat === sessionId),
        reminders: readReminderTimings(answer),
      }
    },
  })
  // `data` is the newest read's: an older answer that comes late is dropped.
  last.current = data

  // Read again when the panel comes into sight, for another chat, and when a
  // turn starts or ends: a schedule's first run makes its chat.
  const read = `${sessionId} ${active} ${isStreaming}`
  const lastRead = useRef(read)
  useEffect(() => {
    if (lastRead.current === read) return
    lastRead.current = read
    if (active) refresh()
  }, [read, active, refresh])

  const schedules = data?.sessionId === sessionId ? data.schedules : NONE
  const reminders = data?.reminders ?? NO_TIMINGS
  // Sorted: which one runs next must not start the observers anew.
  const ids = schedules
    .map((schedule) => schedule.id)
    .sort()
    .join(' ')
  useEffect(() => setWatched(ids), [ids])

  // A reminder's run is no event of the cron worker's: its next one is read at
  // the first minute after this one has passed.
  const now = useMinute(active && schedules.length + observers.length > 0, data, (at) => {
    const passed = observers.some((observer) => {
      const next = observer.ended ? undefined : reminders.get(observer.id)?.nextAt
      return next !== undefined && next <= at
    })
    if (passed) refresh()
  })
  return { schedules, reminders, error, refresh, now }
}

/**
 * The time, once a minute while `ticking` and at each new `read`: what
 * "in 12m" is counted from.
 */
function useMinute(ticking: boolean, read: unknown, onMinute: (at: number) => void): number {
  const [now, setNow] = useState(() => Date.now())
  // A run read just now is not counted from a minute ago.
  useLayoutEffect(() => setNow(Date.now()), [read])
  const latest = useRef(onMinute)
  latest.current = onMinute
  useEffect(() => {
    if (!ticking) return
    const timer = window.setInterval(() => {
      const at = Date.now()
      setNow(at)
      latest.current(at)
    }, 60_000)
    return () => window.clearInterval(timer)
  }, [ticking])
  return now
}
