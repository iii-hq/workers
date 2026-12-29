import type { ExtensionIii } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useCallback, useLayoutEffect, useRef, useState } from 'react'
import type { TmuxApi } from './api'
import { newerSnapshot } from './model'
import type { Overview, PortsSnapshot, SessionsSnapshot } from './types'

let instance = 0

function sessionTree({ tmux, sessions, generated_at_ms }: SessionsSnapshot): SessionsSnapshot {
  return {
    tmux: { ...tmux, error: null },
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

// Each list must answer for itself before an overview can update it in place.
function useSnapshot<T extends SessionsSnapshot | PortsSnapshot>(
  iii: ExtensionIii,
  name: 'sessions' | 'ports',
  read: () => Promise<T>,
  fromOverview: (overview: Overview) => T,
  project: (snapshot: T) => T,
) {
  const [handlerId] = useState(() => `iii::tmux-ui::${name}-${++instance}`)
  const state = useRef({ fresh: false, loading: true })
  const pending = useRef<T | null>(null)
  const live = useWorkerLive<T>({
    iii,
    handlerId,
    sources: ['tmux::on-changed'],
    remember: [`tmux::${name}::list`, {}],
    fetch: async () => {
      const answer = project(await read())
      return newerSnapshot(pending.current, answer)
    },
    onEvent: (current, event) => {
      if (!event) return
      const next = fromOverview(event as Overview)
      if (!Number.isFinite(next?.generated_at_ms)) return
      if (!Array.isArray('sessions' in next ? next.sessions : next.listeners)) return
      // During a read the hook replays the push on the answer. Between reads, ask for a retry too.
      if (!state.current.fresh) {
        pending.current = newerSnapshot(pending.current, project(next))
        if (!state.current.loading) return
        return newerSnapshot(current, pending.current)
      }
      return newerSnapshot(current, next) === current ? current : project(next)
    },
  })
  useLayoutEffect(() => {
    state.current = { fresh: live.fresh, loading: live.loading }
    if (live.fresh || !live.data) pending.current = null
  }, [live.fresh, live.loading, live.data])
  return live
}

export function useTmuxOverview(iii: ExtensionIii, api: TmuxApi) {
  // Only this visit can display a command's diagnostic.
  const [errors] = useState(() => new WeakMap<object, string>())
  const tree = useSnapshot(iii, 'sessions', api.listSessions, (event) => event.sessions, (snapshot) => {
    const view = sessionTree(snapshot)
    if (snapshot.tmux.error) errors.set(view, snapshot.tmux.error)
    return view
  })
  const scan = useSnapshot(iii, 'ports', api.listPorts, (event) => event.ports, (snapshot) => {
    const view = { ...snapshot, error: null }
    if (snapshot.error) errors.set(view, snapshot.error)
    return view
  })
  const { refresh: readTree } = tree
  const { refresh: readPorts } = scan
  const refresh = useCallback(() => {
    readTree()
    readPorts()
  }, [readTree, readPorts])
  const sessions = tree.data
  const ports = scan.data
  return {
    ...tree,
    refresh,
    sessions: sessions && errors.has(sessions)
      ? { ...sessions, tmux: { ...sessions.tmux, error: errors.get(sessions) ?? null } }
      : sessions,
    ports: ports && errors.has(ports) ? { ...ports, error: errors.get(ports) ?? null } : ports,
    portsLoading: scan.loading,
    portsFresh: scan.fresh,
    portsError: scan.error,
  }
}
