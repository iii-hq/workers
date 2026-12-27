import type { ExtensionIii, ObserveSource } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { readSchedules, type Schedule, viewerTimezone } from '../lib/schedules'

interface ChatSchedules {
  sessionId: string
  schedules: readonly Schedule[]
}

const NONE: readonly Schedule[] = []
let instances = 0

/**
 * The saved schedules whose prompts go to this chat, live while the panel is
 * in sight.
 */
export function useChatSchedules({
  iii,
  sessionId,
  active,
  isStreaming,
}: {
  iii: ExtensionIii
  sessionId: string
  active: boolean
  isStreaming: boolean
}): { schedules: readonly Schedule[]; error: string | null; refresh: () => void; now: number } {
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
      return { sessionId, schedules: readSchedules(answer).filter((schedule) => schedule.chat === sessionId) }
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
  // Sorted: which one runs next must not start the observers anew.
  const ids = schedules
    .map((schedule) => schedule.id)
    .sort()
    .join(' ')
  useEffect(() => setWatched(ids), [ids])
  return { schedules, error, refresh, now: useMinute(active && schedules.length > 0, data) }
}

/**
 * The time, once a minute while `ticking` and at each new `read`: what
 * "in 12m" is counted from.
 */
function useMinute(ticking: boolean, read: unknown): number {
  const [now, setNow] = useState(() => Date.now())
  // A run read just now is not counted from a minute ago.
  useLayoutEffect(() => setNow(Date.now()), [read])
  useEffect(() => {
    if (!ticking) return
    const timer = window.setInterval(() => setNow(Date.now()), 60_000)
    return () => window.clearInterval(timer)
  }, [ticking])
  return now
}
