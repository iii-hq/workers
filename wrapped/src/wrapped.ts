import { type Call, createChatReader } from './chats.ts'
import { buildHistory } from './history.ts'
import { buildReport } from './report/report.ts'
import type { Response } from './report/types.ts'
import { REQUEST } from './schema.ts'
import { currentYear, knownTimeZone, yearBounds } from './year.ts'

export interface Request {
  year?: number
  time_zone?: string
}

const FIELDS = Object.keys(REQUEST.properties)

/** A misspelt `time_zone` would count the whole year in UTC. The engine adds fields of its own, which start with `_`. */
function refuseUnknownFields(request: Request | null | undefined) {
  const unknown = Object.keys(request ?? {}).filter((field) => !FIELDS.includes(field) && !field.startsWith('_'))
  if (unknown.length > 0)
    throw new Error(
      `wrapped::report takes ${FIELDS.join(' and ')}, not ${unknown.map((f) => JSON.stringify(f)).join(', ')}`,
    )
}

export function createWrapped(call: Call, now: () => number = Date.now) {
  const readChats = createChatReader(call, now)
  /** Two windows that ask at once wait for the same count. */
  const running = new Map<string, Promise<Response>>()
  /** Counts take turns: the store also serves the chats people are in, and the next one knows what this one read. */
  let last: Promise<unknown> = Promise.resolve()
  return async (request: Request | null | undefined): Promise<Response> => {
    refuseUnknownFields(request)
    const timeZone = knownTimeZone(request?.time_zone)
    const thisYear = new Date(now()).getUTCFullYear()
    const year = request?.year ?? currentYear(now(), timeZone)
    if (!Number.isInteger(year) || year < 2000 || year > thisYear + 1)
      throw new Error(`year must be a whole number from 2000 to ${thisYear + 1}`)
    const key = `${year} ${timeZone}`
    const known = running.get(key)
    if (known) return known
    const counting = last.then(() => count(year, timeZone)).finally(() => running.delete(key))
    last = counting.catch(() => {})
    running.set(key, counting)
    return counting
  }

  async function count(year: number, timeZone: string): Promise<Response> {
    const { from, until } = yearBounds(year, timeZone)
    const { chats, unread } = await readChats(from, until)
    const report = buildReport(buildHistory(chats, from, until), year, timeZone)
    const shown = new Set(
      [report.longestThread, ...(report.away?.spans ?? []), ...(report.workday?.threads ?? [])].map(
        (part) => part?.threadId,
      ),
    )
    const titles = Object.fromEntries(
      chats.flatMap(({ session: { session_id, title } }) =>
        title && shown.has(session_id) ? [[session_id, title]] : [],
      ),
    )
    return { report, titles, unread_chats: unread }
  }
}
