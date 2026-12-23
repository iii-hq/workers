// Where the person is, for the agent (`ChatContext`): the route says the place and what its address names, and the
// place adds what is picked in it (a check's row, log lines), through its page's mini chat. The mini chat sends it with
// what the person asks, and shows it, so the person sees what "this" is.
import { createContext, useCallback, useContext, useEffect, useState } from 'react'
import { plural, problemTitle } from './model'
import type { Route } from './route'
import type { ChatContext, Status } from './types'

/** The page's own pick (each pane mounts its page, with its mini chat): one pane's never reaches another's. */
export const ChatPick = createContext<((c: ChatContext | null) => void) | null>(null)

/** A place's pick while it is on screen (null: nothing picked). Outside a page with a mini chat it says nothing. */
export function useChatPick(c: ChatContext | null) {
  const put = useContext(ChatPick)
  const key = JSON.stringify(c)
  useEffect(() => {
    if (!put) return
    put(c)
    return () => put(null)
  }, [key, put])
}

/** The page's pick, and the setter its places get through `ChatPick`. */
export function usePickState(): [ChatContext | null, (c: ChatContext | null) => void] {
  const [pick, setPick] = useState<ChatContext | null>(null)
  const put = useCallback(
    (c: ChatContext | null) => setPick((now) => (JSON.stringify(now) === JSON.stringify(c) ? now : c)),
    [],
  )
  return [pick, put]
}

/** The place of a route, with what its address names. */
export function routeContext(r: Route | null | undefined, s: Status): ChatContext {
  switch (r?.at) {
    case 'deploy':
      return r.deploy ? { place: 'deployment', deployment_id: r.deploy } : { place: 'check', check_id: s.check?.id }
    case 'env':
      return r.deploy ? { place: 'deployment', deployment_id: r.deploy } : { place: 'overview' }
    case 'deployments':
      return { place: 'deployment' }
    case 'logs':
      return { place: 'logs', worker: r.worker, since: r.since, until: r.until, deployment_id: r.deploy }
    case 'secrets':
      return { place: 'secrets' }
    case 'settings':
      return { place: 'settings' }
    default:
      return { place: 'overview' }
  }
}

/** What the person talks about now: the route's place, with that place's pick. */
export function chatScope(r: Route | null | undefined, s: Status, picked: ChatContext | null): ChatContext {
  const base = routeContext(r, s)
  return picked && picked.place === base.place ? { ...base, ...picked } : base
}

const PLACE = {
  overview: 'Overview',
  check: 'Check',
  deployment: 'Deployments',
  logs: 'Logs',
  settings: 'Settings',
  secrets: 'Secrets & variables',
} as const

/** The scope in a few words: "Check · No healthcheck", "Logs · api · 3 lines selected". */
export function scopeWords(c: ChatContext, s: Status): string {
  const p = c.problem_id && c.problem_id !== 'local_run' ? s.check?.problems.find((x) => x.id === c.problem_id) : null
  const d = c.deployment_id ? s.deploys.find((x) => x.id === c.deployment_id) : null
  return [
    PLACE[c.place],
    p ? problemTitle(p) : c.problem_id === 'local_run' ? 'The local run' : null,
    c.stage && !p ? `${c.stage} stage` : null,
    d ? `Deployment #${d.number}` : null,
    c.place === 'logs' ? (c.worker ?? null) : null,
    c.excerpt?.length ? `${plural(c.excerpt.length, 'line')} selected` : null,
    c.name ?? null,
  ]
    .filter(Boolean)
    .join(' · ')
}
