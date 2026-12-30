import { useEffect, useRef } from 'react'
import type { SessionMarks } from '@/lib/session-marks'
import type { PlacedSessions } from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'

const RETRY_MS = 2_000
const RETRY_AT_MOST_MS = 60_000
/** As many as the store reads by itself at a time (`nextRevalidationBatch`). */
const READ_AT_ONCE = 50

/**
 * Reads every session of one kind each time the list was read from its top.
 * What this tab held for one and the read leaves out is asked about by itself:
 * another device changed it while this one was not listening.
 */
export function usePlacedSessions<Mark>({
  enabled,
  listReads,
  list,
  marks,
  holds,
  beginRead,
  readAgain,
}: {
  enabled: boolean
  listReads: number
  list: () => Promise<PlacedSessions>
  marks: SessionMarks<Mark>
  /** Whether the read should have had this one. */
  holds: (id: string, mark: Mark) => boolean
  beginRead: () => (metas: readonly SessionMeta[]) => void
  readAgain: (id: string) => void
}) {
  const latest = useRef({ list, holds, beginRead, readAgain })
  useEffect(() => {
    latest.current = { list, holds, beginRead, readAgain }
  })
  useEffect(() => {
    if (!enabled || listReads === 0) return
    let over = false
    let retry: ReturnType<typeof setTimeout> | undefined
    // Another device may have taken a big group apart meanwhile.
    const askAbout = (ids: readonly string[]) => {
      for (const id of ids.slice(0, READ_AT_ONCE)) latest.current.readAgain(id)
      const rest = ids.slice(READ_AT_ONCE)
      if (rest.length > 0) retry = setTimeout(() => askAbout(rest), RETRY_MS)
    }
    const read = (delay: number) => {
      const add = latest.current.beginRead()
      const began = marks.begin()
      latest.current.list().then(
        ({ sessions, complete }) => {
          if (over) return
          add(sessions)
          if (!complete) return
          const found = new Set(sessions.map((meta) => meta.session_id))
          const missing = marks.marked().filter((id) => {
            const mark = marks.known(id)
            if (found.has(id) || marks.newsSince(id, began)) return false
            return mark !== undefined && latest.current.holds(id, mark)
          })
          askAbout(missing)
        },
        // The list itself still has the newest of them.
        () => {
          if (over) return
          retry = setTimeout(
            () => read(Math.min(delay * 2, RETRY_AT_MOST_MS)),
            delay,
          )
        },
      )
    }
    read(RETRY_MS)
    return () => {
      over = true
      clearTimeout(retry)
    }
  }, [enabled, listReads, marks])
}
