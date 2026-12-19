import {
  Button,
  EmptyState,
  type Host,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Activity } from '@iii-workers/icons'
import { useCallback, useEffect, useState } from 'react'

const DESCRIPTION = "What's running on this machine, and what needs you."

interface ActivityRow {
  id: string
  name: string
  label: string
  observed_state: string
}

interface ListResponse {
  activities: ActivityRow[]
  status: 'starting' | 'reconciling' | 'ready'
}

/** The placeholder Activity page: the rows of `control-plane::activities::list`. */
export function ActivityPage({ host, onRequestClose }: { host: Host } & PageRenderProps) {
  const [data, setData] = useState<ListResponse | null>(null)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      setData(await host.iii.call<ListResponse>('control-plane::activities::list', {}))
      setError(null)
    } catch (cause) {
      setError(errorMessage(cause))
    }
  }, [host])

  useEffect(() => {
    void load()
  }, [load])

  return (
    <PageShell>
      <PageHeader
        icon={<Activity />}
        title="Activity"
        description={DESCRIPTION}
        onClose={onRequestClose}
      />
      <PageBody>
        <PageMain>
          {error ? (
            <StatusPanel
              variant="alert"
              headline="The control plane did not answer"
              detail={`${error} Check that the control-plane worker is running, then try again.`}
              action={<Button onClick={() => void load()}>Try again</Button>}
            />
          ) : data === null ? (
            <p className="cp-ui-meta">Loading activity…</p>
          ) : data.activities.length === 0 ? (
            <EmptyState
              icon={Activity}
              title="Nothing is running"
              description="Agent sessions, workflow runs, jobs and browsers show up here as they start."
            />
          ) : (
            <ul className="cp-ui-list">
              {data.activities.map((row) => (
                <li key={row.id} className="cp-ui-row">
                  <span>{row.name}</span>
                  <span className="cp-ui-meta">
                    {row.label} · {row.observed_state}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </PageMain>
      </PageBody>
    </PageShell>
  )
}
