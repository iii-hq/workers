import type { Host } from '@iii-dev/console-ui'
import { newId } from '../saved/draft'
import { allowScheduleCalls, createSchedule } from './api'

type Request = Omit<Parameters<typeof createSchedule>[1], 'sessionId'>

/** The chat a new schedule is made in. The page names it before the send, so
    it knows that chat when it is made and can allow its two calls. A schedule
    that couldn't be sent leaves nothing behind for the next chat. */
export function ownChat(host: Host, open: (sessionId: string) => void) {
  let awaited: string | null = null
  /** `session::on-created` named a chat. `harness::send` resolves only when the
      whole turn is done: this is the moment worth following, and the last one
      before the turn's first call meets the approval gate. */
  const created = (sessionId: string | undefined): boolean => {
    if (!sessionId || sessionId !== awaited) return false
    awaited = null
    void allowScheduleCalls(host, sessionId)
    open(sessionId)
    return true
  }
  const start = async (request: Request): Promise<string> => {
    const own = `cron-ui-${newId()}`
    awaited = own
    try {
      const sessionId = await createSchedule(host, { ...request, sessionId: own })
      // Usually the observer got there first; this covers a session-manager
      // that does not host session::on-created.
      if (!created(sessionId)) open(sessionId)
      return sessionId
    } finally {
      if (awaited === own) awaited = null
    }
  }
  return { created, start }
}
