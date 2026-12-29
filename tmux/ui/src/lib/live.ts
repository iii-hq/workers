import type { ExtensionIii } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useRef, useState } from 'react'
import type { TmuxApi } from './api'
import { newerSnapshot } from './model'
import type { Overview, PortsSnapshot, SessionsSnapshot } from './types'

let instance = 0

// The overview also carries account details and program-supplied pane titles.
function sessionTree({ tmux, sessions, generated_at_ms }: SessionsSnapshot): SessionsSnapshot {
  return {
    tmux,
    generated_at_ms,
    sessions: sessions.map((session) => ({
      ...session,
      windows: session.windows.map((window) => ({
        ...window,
        panes: window.panes.map(({ id, index, active, pid, command, cwd, width, height, dead, agent, compose, ports }) => ({
          id, index, active, pid, command, cwd, width, height, dead, compose, ports,
          title: '',
          agent: agent && { ...agent, title: null },
        })),
      })),
    })),
  }
}

interface Snapshot {
  sessions: SessionsSnapshot
  ports: PortsSnapshot | null
}

function update(snapshot: Snapshot, event: unknown): Snapshot | undefined {
  const next = event as Overview | null
  if (!Array.isArray(next?.sessions?.sessions) || !Array.isArray(next?.ports?.listeners)) return
  if (!Number.isFinite(next.sessions.generated_at_ms) || !Number.isFinite(next.ports.generated_at_ms)) return
  const sessions = newerSnapshot(snapshot.sessions, next.sessions)
  const ports = newerSnapshot(snapshot.ports, next.ports)
  if (sessions === snapshot.sessions && ports === snapshot.ports) return snapshot
  return { sessions: sessions === snapshot.sessions ? sessions : sessionTree(sessions), ports }
}

export function useTmuxOverview(iii: ExtensionIii, api: TmuxApi) {
  const [handlerId] = useState(() => `iii::tmux-ui::changed-${++instance}`)
  const read = useRef(0)
  const [portsOnly, setPortsOnly] = useState<PortsSnapshot | null>(null)
  const { data, ...state } = useWorkerLive<Snapshot>({
    iii,
    handlerId,
    sources: ['tmux::on-changed'],
    remember: ['tmux::sessions::list', {}, 'tmux::ports::list', {}],
    fetch: async () => {
      const request = ++read.current
      const [sessions, scan] = await Promise.allSettled([api.listSessions(), api.listPorts()])
      const ports = scan.status === 'fulfilled' ? scan.value : null
      // The port scan is still useful when listing sessions failed, and vice versa.
      if (request === read.current) setPortsOnly(sessions.status === 'rejected' ? ports : null)
      if (sessions.status === 'rejected') throw sessions.reason
      return { sessions: sessionTree(sessions.value), ports }
    },
    onEvent: update,
  })
  const ports = data?.ports ?? null
  return {
    ...state,
    sessions: data?.sessions ?? null,
    ports: state.error && portsOnly ? newerSnapshot(ports, portsOnly) : ports,
  }
}
