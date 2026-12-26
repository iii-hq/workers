import { type Call, createChatReader } from './chats.ts'
import { buildHistory } from './history.ts'
import { buildReport } from './report/report.ts'
import type { Response } from './report/types.ts'
import { currentYear, supportedTimeZone, yearBounds } from './year.ts'

export interface Request {
  year?: number
  time_zone?: string
}

export function createWrapped(call: Call, now: () => number = Date.now) {
  const readChats = createChatReader(call)
  /** Two windows that ask at once wait for the same count. */
  const running = new Map<string, Promise<Response>>()
  return (request: Request | null | undefined): Promise<Response> => {
    const key = JSON.stringify([request?.year, request?.time_zone])
    const known = running.get(key)
    if (known) return known
    const counting = count(request).finally(() => running.delete(key))
    running.set(key, counting)
    return counting
  }

  async function count(request: Request | null | undefined): Promise<Response> {
    const timeZone = supportedTimeZone(request?.time_zone)
    const thisYear = new Date(now()).getUTCFullYear()
    const year = request?.year ?? currentYear(now(), timeZone)
    if (!Number.isInteger(year) || year < 2000 || year > thisYear + 1)
      throw new Error(`year must be a whole number from 2000 to ${thisYear + 1}`)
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
