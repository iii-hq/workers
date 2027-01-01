import { getIiiClient } from '@/lib/iii-client'
import { getTurnStatus } from './harness-send'

/** So long a message waits for the answer, for instance while the connection is gone. */
const WAIT_MS = 3_000

/**
 * Whether iii's harness holds a turn of this chat, from the record it refuses
 * a repeated `options.agent` by. `false` too when it doesn't say in time.
 */
export function harnessHoldsTurn(sessionId: string): Promise<boolean> {
  const asked = getIiiClient()
    .then((client) => getTurnStatus(client, sessionId))
    .then((status) => Boolean(status?.turn_id))
    .catch(() => false)
  const late = new Promise<boolean>((done) => {
    setTimeout(() => done(false), WAIT_MS)
  })
  return Promise.race([asked, late])
}
