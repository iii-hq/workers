// What your agent is doing, said once: the title, the line under it, its buttons and the steps it is on. The check's
// bar, a failed deployment's bar and the floating window all read this, so none keeps a copy of the words or of the actions.
import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { AgentControls, type BarMark } from './AgentRow'
import { canOpenChat, lostDraft, openAgentChat } from './handoff'
import { agentAsks, agentScope, minutesLabel, plural, sendLabel, UNSENT, unsent, waitsFor } from './model'
import type { AgentRun, Status } from './types'

/** Where the agent is: what the bar and the window say, and which of them show it. */
export type AgentPhase =
  | 'asks'
  | 'done'
  | 'stalled'
  | 'waiting'
  | 'unsent'
  | 'lost'
  | 'starting'
  | 'working'
  | 'stopped'
  | 'gaveup'

export type AgentBarView = {
  phase: AgentPhase
  mark: BarMark
  title: string
  sub?: ReactNode
  acts: ReactNode
}

/** The agent works in the person's folder or in a copy of it. */
export const whereWords = (s: Status) =>
  s.project?.workspace?.mode === 'checkout' ? 'in your folder' : 'in a separate copy'

/** The check's bar: what the agent on the check says and asks, with its chat and Stop; null when nothing is to be said. */
export function checkBar(x: {
  host: Host
  status: Status
  now: number
  /** The shown check is of a source the person replaced: the bar says nothing of it. */
  replaced: boolean
  /** A hand-off exists and the check is not ready (or a deploy fix is on). */
  engaged: boolean
  asks: boolean
  ready: boolean
  running: boolean
  /** The problems the agent has to fix. */
  problems: number
  folder?: string
  nudge: { line: string; chat: boolean } | null
  canAsk: boolean
  ask: () => void
  /** For the window: the working state's chat button says it as the window does. */
  float?: boolean
}): AgentBarView | null {
  const { host, status: s, now, replaced, engaged, asks, problems, folder, nudge, float } = x
  const a = s.agent
  if (replaced || !a) return null
  const idle = a.last_activity_at ? now - Date.parse(a.last_activity_at) : 0
  const chatEnd = (label: string | false) => (
    <AgentControls host={host} agent={a} branch={s.project?.workspace?.branch} chat={label} />
  )
  if (engaged || asks) {
    const note = [folder, nudge?.line].filter(Boolean).join(' ')
    if (asks)
      return {
        phase: 'asks',
        mark: 'warn',
        title: 'Your agent is waiting for your answer',
        sub: a.question ?? 'Your agent has a question in its chat.',
        acts: chatEnd('Answer in the chat'),
      }
    if (a.state === 'waiting_for_you')
      return {
        phase: 'done',
        mark: 'ok',
        title: "Your agent's part is done",
        sub: a.question ?? note,
        acts: chatEnd('Open chat'),
      }
    if (a.state === 'stalled')
      return {
        phase: 'stalled',
        mark: 'warn',
        title: 'Your agent stopped making progress',
        sub: [
          a.question ??
            `${a.last_activity_at ? `No progress for ${minutesLabel(idle)}.` : 'No progress.'} It may be stuck: ${a.session_id && canOpenChat(host) ? 'open its chat, or stop it' : 'stop it, or check again'}.`,
          note,
        ]
          .filter(Boolean)
          .join(' '),
        acts: chatEnd(nudge?.chat || (a.session_id && canOpenChat(host)) ? 'Open chat' : false),
      }
    if (a.state === 'waiting')
      return {
        phase: 'waiting',
        mark: 'live',
        title: `Your agent waits${waitsFor(a)}`,
        sub: [a.last_activity_at ? `waiting ${minutesLabel(idle)}.` : null, note].filter(Boolean).join(' '),
        acts: chatEnd('Open chat'),
      }
    if (unsent(a))
      return {
        phase: 'unsent',
        mark: 'dashed',
        title: 'Send the message in the chat',
        sub: [UNSENT, folder].filter(Boolean).join(' '),
        acts: chatEnd('Open chat'),
      }
    if (a.state === 'starting')
      return {
        phase: 'starting',
        mark: 'ring',
        title: 'Your agent is starting',
        sub: [problems ? `Opening its chat with the ${plural(problems, 'problem')}.` : 'Opening its chat.', folder]
          .filter(Boolean)
          .join(' '),
        acts: chatEnd('Open chat'),
      }
    const scoped = agentScope(s) ?? []
    return {
      phase: 'working',
      mark: 'live',
      title: problems
        ? `Your agent is fixing ${plural(scoped.length || problems, 'problem')}`
        : 'Your agent is checking its fix',
      sub: [
        `working ${minutesLabel(now - Date.parse(a.started_at))}, ${whereWords(s)}${a.current ? ` · ${a.current}` : ''}`,
        folder,
      ]
        .filter(Boolean)
        .join('. '),
      acts: chatEnd(float ? 'Talk to it in the chat' : 'Open chat'),
    }
  }
  if (a.state === 'stopped' && !x.ready && !x.running && problems)
    return {
      phase: 'stopped',
      mark: 'dashed',
      title: 'You stopped your agent',
      sub: `${plural(problems, 'problem')} ${problems === 1 ? 'is' : 'are'} still its to fix.`,
      acts: (
        <Button variant="secondary" disabled={!x.canAsk} onClick={x.ask}>
          {sendLabel(s, 'ready', 'Fix with your agent')}
        </Button>
      ),
    }
  if (a.state === 'done' && !x.ready && !x.running && problems)
    return {
      phase: 'gaveup',
      mark: 'warn',
      title: `Your agent couldn't fix ${plural(problems, 'problem')}`,
      sub: 'It stopped before everything was fixed. Read what it tried in its chat, ask it to finish, or check again.',
      acts: (
        <span className="iii-cloud-agent-acts">
          {a.session_id && canOpenChat(host) ? (
            <Button variant="secondary" onClick={() => void openAgentChat(host, s)}>
              Read what it tried
            </Button>
          ) : null}
          <Button variant="secondary" disabled={!x.canAsk} onClick={x.ask}>
            {sendLabel(s, 'ready', 'Ask your agent to finish')}
          </Button>
        </span>
      ),
    }
  return null
}

/** A failed deployment's bar: your agent on that failure, its state, what it says or asks, its chat and Stop. */
export function failureBar(host: Host, status: Status, now: number): AgentBarView | null {
  const a = status.agent
  if (!a || (a.kind ?? status.handoff_brief?.kind) !== 'deploy_fix') return null
  const acts = (chat: string) => (
    <AgentControls host={host} agent={a} branch={status.project?.workspace?.branch} chat={chat} />
  )
  if (agentAsks(status))
    return {
      phase: 'asks',
      mark: 'warn',
      title: 'Your agent is waiting for your answer',
      sub: a.question ?? 'It has a question in its chat.',
      acts: acts('Answer in the chat'),
    }
  switch (a.state) {
    case 'starting':
      if (lostDraft(status))
        return {
          phase: 'lost',
          mark: 'dashed',
          title: "Your agent's message waits in a chat this tab lost",
          sub: 'Open it again to send the message.',
          acts: acts('Open it again'),
        }
      if (unsent(a))
        return {
          phase: 'unsent',
          mark: 'dashed',
          title: 'Send the message in the chat',
          sub: UNSENT,
          acts: acts('Open chat'),
        }
      return {
        phase: 'starting',
        mark: 'ring',
        title: 'Your agent is starting',
        sub: 'Opening its chat with this failure.',
        acts: acts('Open chat'),
      }
    case 'working':
      return {
        phase: 'working',
        mark: 'live',
        title: 'Your agent is fixing this failure',
        sub: `working ${minutesLabel(now - Date.parse(a.started_at))}, in a separate copy${a.current ? ` · ${a.current}` : ''}`,
        acts: acts('Open chat'),
      }
    case 'waiting':
      return { phase: 'waiting', mark: 'live', title: `Your agent waits${waitsFor(a)}`, acts: acts('Open chat') }
    case 'waiting_for_you':
      return {
        phase: 'done',
        mark: 'ok',
        title: "Your agent's part is done",
        sub: a.question ?? undefined,
        acts: acts('Open chat'),
      }
    case 'stalled':
      return {
        phase: 'stalled',
        mark: 'warn',
        title: 'Your agent stopped making progress',
        sub: a.question ?? 'It may be stuck: open its chat, or stop it.',
        acts: acts('Open chat'),
      }
    default:
      return null
  }
}

export type AgentStep = { key: string; label: string; detail?: string; state: 'done' | 'now' | 'next' }

/**
 * The way the agent takes, step by step, from what the page knows: the problems it has left, the values it may set, the
 * check that follows its fixes, the deploy it may make. The first step not done is the one going on.
 */
export function agentSteps(x: {
  agent: AgentRun
  /** The check's findings, and how many of them are the agent's to fix; the one it is on is `at` of them (1-based). */
  found: number
  toFix: number
  left: number
  at: number
  valuesLeft: number
  /** Where the one it is on is (a file and line), and how many it has fixed already. */
  where?: string | null
  fixed: number
  checked: boolean
  env: string
  may: { may_deploy: boolean; may_fill: boolean } | null
}): AgentStep[] {
  const { agent, found, toFix, left, at, valuesLeft, checked, env, may, where, fixed } = x
  const all = !!may
  const rows: { key: string; label: string; detail?: string; done: boolean }[] = [
    {
      key: 'read',
      label: `Read the check: ${plural(found, 'finding')}, ${toFix} to fix`,
      done: agent.state !== 'starting',
    },
    {
      key: 'fix',
      label: left ? `Fixing ${at ? `problem ${at} of ${toFix}` : plural(left, 'problem')}` : 'Fixed what it could',
      detail: [where, fixed ? `${fixed} fixed, committed in its copy` : null].filter(Boolean).join(' · ') || undefined,
      done: left === 0,
    },
    ...(may?.may_fill
      ? [
          {
            key: 'values',
            label: 'Set the values it can',
            detail: valuesLeft ? `${valuesLeft} not set; it asks for the ones only you know` : undefined,
            done: valuesLeft === 0,
          },
        ]
      : []),
    { key: 'check', label: 'Check again', detail: 'here, the way iii cloud will run it', done: checked },
    ...(all && may?.may_deploy
      ? [{ key: 'deploy', label: `Deploy to ${env}`, detail: 'when the check passes', done: false }]
      : []),
  ]
  const now = rows.findIndex((r) => !r.done)
  return rows.map((r, i) => ({
    key: r.key,
    label: r.label,
    detail: r.detail,
    state: now < 0 || i < now ? 'done' : i === now ? 'now' : 'next',
  }))
}
