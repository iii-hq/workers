import { Button, Card, type Host, IconButton } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import type { RemoteApi } from '@iii-workers/device-ui'
import { X } from '@iii-workers/icons'
import { useEffect, useState } from 'react'

/** `devices::on-paid` (devices/src/events.rs). */
export interface Paid {
  device: string
  model: string
  source: string
  at_most: string
  by: string
}

const HANDLER = 'devices::paid-started'

/**
 * On every open page of the console: something that costs money was started. It
 * stays until somebody puts it away, as nobody may have wanted it.
 */
export function PaidNotice({ host, api }: { host: Host; api: RemoteApi }) {
  const [started, setStarted] = useState<Paid[]>([])
  const [busy, setBusy] = useState<string | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  const { iii } = host

  useEffect(() => {
    const off = iii.on(HANDLER, (event: unknown) => {
      const paid = event as Paid
      if (paid?.device) setStarted((all) => [...all.filter((one) => one.device !== paid.device), paid])
    })
    const stop = iii.observe({ function_id: 'devices::on-paid' }, `${HANDLER}::${iii.browserId}`)
    return () => {
      off()
      stop()
    }
  }, [iii])

  const away = (device: string) => setStarted((all) => all.filter((one) => one.device !== device))
  const close = async (paid: Paid) => {
    setBusy(paid.device)
    setProblem(null)
    try {
      const { devices, coming } = await api.list()
      const open = devices.find((one) => one.id === paid.device) ?? coming.find((one) => one.id === paid.device)
      if (open) await api.close(open)
      away(paid.device)
    } catch (error) {
      setProblem(errorMessage(error))
    } finally {
      setBusy(null)
    }
  }

  if (started.length === 0) return null
  return (
    <div data-iii-ui="devices" className="devices-ui-paid">
      {started.map((paid) => (
        <Card key={paid.device} role="alert" className="devices-ui-paid-card">
          <p className="devices-ui-title">{paid.model} was started. It costs money</p>
          <p className="devices-ui-hint">
            At {paid.source}, {paid.by}. At most {paid.at_most}.
          </p>
          {problem ? <p className="devices-ui-hint">{problem}</p> : null}
          <div className="devices-ui-actions">
            <Button variant="secondary" size="sm" disabled={busy !== null} onClick={() => void close(paid)}>
              {busy === paid.device ? 'Closing…' : 'Close it'}
            </Button>
            <IconButton label="Put away" onClick={() => away(paid.device)}>
              <X size={16} aria-hidden />
            </IconButton>
          </div>
        </Card>
      ))}
    </div>
  )
}
