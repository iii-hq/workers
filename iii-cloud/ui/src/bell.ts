import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useId, useRef } from 'react'
import type { Alerts, CloudAlert, Connection } from './types'

// The bell never shows the worker's error detail. Only keep the menu fields.
function menu(alerts: CloudAlert[], rev = 0) {
  return {
    rev,
    alerts: alerts.map(({ id, project, environment, environment_id, cloud_project_id, kind, title, at, deployment }) => ({
      id,
      project,
      environment,
      environment_id,
      cloud_project_id,
      kind,
      title,
      at,
      deployment: deployment && { id: deployment.id, number: deployment.number },
      detail: '',
    })),
  }
}

export function useBell(host: Host, connection: Connection) {
  const pane = useId().replace(/[^a-zA-Z0-9]/g, '')
  const { user, teams, status } = connection
  const latest = useRef(0)
  return useWorkerLive({
    iii: host.iii,
    handlerId: `iii::iii-cloud-ui::alerts::bell::${pane}`,
    sources: [{ function_id: 'iii-cloud::on-change', filters: { 'input.kind': { $eq: 'alerts' } } }],
    remember: status === 'connected' && user ? ['iii-cloud::alerts', user.id, teams.map((t) => t.id)] : undefined,
    fetch: async () => {
      const rev = latest.current
      const result = await host.iii.call<Alerts>('iii-cloud::alerts', {})
      return menu(result?.alerts ?? [], rev)
    },
    onEvent: (shown, event) => {
      // One version for the whole list, including dismissals.
      const e = event as { kind?: string; record?: Alerts; rev?: number } | null
      if (e?.kind !== 'alerts' || !Array.isArray(e.record?.alerts) || typeof e.rev !== 'number') return undefined
      latest.current = Math.max(latest.current, shown.rev, e.rev)
      return e.rev <= shown.rev ? shown : menu(e.record.alerts, e.rev)
    },
  })
}
