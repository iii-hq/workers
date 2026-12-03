// The agent's window, once for the whole page: it floats over every place while an agent is at work (the Check, the
// Overview, a deployment, Logs, Settings...). It opens when the agent starts a piece of work; made small, it stays a
// pill until the agent starts the next one. What it says comes from agentView; the steps come from the check.
import type { Host } from '@iii-dev/console-ui'
import { type ReactNode, useEffect, useMemo, useState } from 'react'
import { AgentFloat, FloatState, pillWords } from './AgentFloat'
import { agentNudge, agentSteps, checkBar, failureBar, isFloating, whereWords } from './agentView'
import { FOLDER_NOTE, useFolderNote } from './asked'
import { findings, location, needsYou } from './findings'
import { canOpenChat, chatOf, openAgentChat } from './handoff'
import { useChecking } from './hub'
import { agentAsks, agentOn, agentScope, minutesLabel, workingOnIds } from './model'
import { useNow } from './parts'
import type { Status } from './types'

/** The page's children, and the agent's window over them while an agent is at work. */
export function WithAgentWindow({ host, status: s, children }: { host: Host; status: Status; children: ReactNode }) {
  const [small, onSmall] = useState(false)
  const a = s.agent
  const on = agentOn(s)
  // A new piece of work (a new hand-off, or the agent going back to work) opens the window again.
  const working = on && a?.state === 'working'
  useEffect(() => onSmall(false), [a?.handoff_id, working])
  const value = useMemo(() => ({ small, onSmall }), [small])
  return (
    <FloatState.Provider value={value}>
      {children}
      {on ? <Window host={host} status={s} small={small} onSmall={onSmall} /> : null}
    </FloatState.Provider>
  )
}

function Window({
  host,
  status: s,
  small,
  onSmall,
}: {
  host: Host
  status: Status
  small: boolean
  onSmall: (small: boolean) => void
}) {
  const now = useNow(1000)
  const a = s.agent
  const c = s.check
  const envId = c?.environment_id ?? s.project?.environment?.id ?? ''
  const running = useChecking(host, envId) || c?.run?.status === 'running'
  const folder = useFolderNote(c?.id) ? FOLDER_NOTE : undefined
  const kind = a?.kind ?? s.handoff_brief?.kind
  const f = findings(s)
  const open = f.agent.filter((i) => !i.fixed && i.severity === 'block')
  const scoped = agentScope(s) ?? []
  const current = workingOnIds(s)
  const leader = a?.state === 'working' ? (open.find((i) => i.problem && current.has(i.problem.id)) ?? open[0]) : null
  const missing = needsYou(s).values.length
  const bar =
    kind === 'deploy_fix'
      ? failureBar(host, s, now)
      : checkBar({
          host,
          status: s,
          now,
          replaced: !!c && !!s.check_stale && !running,
          engaged: true,
          asks: agentAsks(s),
          ready: !!c?.ready && !running,
          running,
          problems: open.length,
          locks: 0,
          byYou: false,
          folder,
          nudge: agentNudge(host, s, {
            lines: open.length,
            failedRun: c?.run?.status === 'failed',
            agentRun: false,
            running,
            missing,
          }),
          canAsk: false,
          ask: () => undefined,
          float: true,
        })
  if (!a || !bar || !isFloating(bar.phase)) return null
  const doing = bar.phase === 'working' && kind === 'auto'
  const since = minutesLabel(now - Date.parse(a.started_at))
  const steps = agentSteps({
    agent: a,
    found: c?.problems.length ?? 0,
    toFix: scoped.length || open.length,
    left: open.length,
    at: leader ? open.indexOf(leader) + 1 : 0,
    fixed: Math.max(0, (scoped.length || open.length) - open.length),
    where: leader ? location(leader.file, leader.line, leader.target) : null,
    valuesLeft: missing,
    checked: !!c?.ready && !running,
    env: s.project?.environment?.name ?? '',
    may: s.handoff_brief?.auto ?? null,
  })
  return (
    <AgentFloat
      small={small}
      onSmall={onSmall}
      label={doing ? 'Your agent, doing it for you' : 'Your agent'}
      title={doing ? 'Doing it for you' : bar.title}
      sub={doing ? `Your agent · ${since} so far · ${whereWords(s, 'in its own copy')}` : bar.sub}
      steps={steps}
      last={bar.phase === 'working' ? a.current : null}
      askFirst={s.handoff_brief?.auto ? !s.handoff_brief.auto.may_deploy : null}
      acts={bar.acts}
      pill={pillWords(steps, bar.phase, since)}
      onChat={canOpenChat(host) && chatOf(a) ? () => void openAgentChat(host, s) : undefined}
    />
  )
}
