import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useId, useState } from 'react'
import type { Session } from './model'
import { STATUS_READ, useTimedRefresh } from './use-timed-refresh'

const SESSION_LIST_KINDS = [
  'session.connected',
  'session.disconnected',
  'session.paired',
  'session.failed',
  'session.logged_out',
  'pairing.qr',
]

export function useSessionList(host: Host, configurationId: string) {
  const instance = useId()
  // Only this mount can see a sign-in in progress. Match each read to its own
  // answer, since a slow read can finish after the next one.
  const [current] = useState(() => new WeakMap<string[], Session[]>())
  const list = useWorkerLive({
    iii: host.iii,
    sources: [{ function_id: 'whatsapp::on-events', filters: { 'input.kind': { $in: SESSION_LIST_KINDS } } }],
    handlerId: `iii::whatsapp-ui::sessions::${instance}`,
    remember: ['whatsapp::sessions::list', configurationId],
    fetch: async () => {
      const rows = await host.iii.call<Session[]>('whatsapp::sessions::list', undefined, STATUS_READ)
      const sessions = rows.map(({ session_id, status, created_at_ms }) => ({ session_id, status, created_at_ms }))
      const overview = sessions
        .filter(({ status }) => status !== 'starting' && status !== 'pairing')
        .map(({ session_id }) => session_id)
      current.set(overview, sessions)
      return overview
    },
  })
  useTimedRefresh(list, list.live ? 10000 : 5000)
  return { ...list, names: list.data, data: list.data ? current.get(list.data) : undefined }
}
