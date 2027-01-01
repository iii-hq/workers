import type { Host } from '@iii-dev/console-ui'
import { errorMessage, formatDateTime } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { Server } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'

type Status = { exit_node?: string | null; error?: string | null }
type Reading = { exit: string | null; at: number } | { error: string }

export type ServerRead = Promise<Status>

export function ServerRow({ host, reload, statusRead }: { host: Host; reload: number; statusRead?: ServerRead }) {
  const previous = useRef(statusRead)
  const [reading, setReading] = useState<Reading | null>(null)
  const format = useDateTimeFormat()

  useEffect(() => {
    // Share a page refresh in progress. Opening the section or reloading it needs a fresh read.
    const fromPage = previous.current !== statusRead ? statusRead : undefined
    previous.current = statusRead
    let latest = true
    async function read() {
      try {
        const status = await (fromPage ?? host.iii.call<Status>('tailscale::status', {}))
        if (status.error) throw new Error(status.error)
        if (status.exit_node === undefined) throw new Error('The server did not report its exit node setting.')
        if (latest) setReading({ exit: status.exit_node, at: Date.now() })
      } catch (cause) {
        if (latest) setReading({ error: errorMessage(cause) })
      }
    }
    void read()
    return () => {
      latest = false
    }
  }, [host.iii, reload, statusRead])

  return (
    <div className="ts-server" role="status">
      <span className="ts-actions"><Server size={16} />This server</span>
      {!reading ? 'Reading exit node…' : 'error' in reading ? (
        <span>Unknown. {reading.error}</span>
      ) : (
        <>
          <span>{reading.exit ? `Through ${reading.exit}` : 'No exit node selected'}</span>
          <span className="ts-note">read at {formatDateTime(reading.at, { date: false, time: { timeStyle: 'short' } }, format)}</span>
        </>
      )}
    </div>
  )
}
