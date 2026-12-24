// What your agent is doing, said once: the title, the line under it, its buttons and the steps it is on. The check's
// bar, a failed deployment's bar and the floating window all read this, so none keeps a copy of the words or of the actions.
import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { AgentControls, type BarMark } from './AgentRow'
import { canOpenChat, lostDraft, openAgentChat } from './handoff'
import {
  agentAsks,
  agentScope,
  chatDidntStart,
  heldCall,
  minutesLabel,
  plural,
  sendLabel,
  UNSENT,
  unsent,
  waitsFor,
  wantsTo,
  when,
} from './model'
import type { AgentRun, HandoffKind, Status } from './types'

/** Where the agent is: what the bar and the window say, and which of them show it. */
export type AgentPhase =
  | 'approval'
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

/** The phases the window shows; what only needs a word (send it, done, stopped) stays a bar on the page. */
export const isFloating = (p: AgentPhase) =>
  ['working', 'starting', 'approval', 'asks', 'waiting', 'stalled'].includes(p)

export type AgentBarView = {
  phase: AgentPhase
  mark: BarMark
  title: string
  sub?: ReactNode
  acts: ReactNode
}

/** The agent works in the person's folder or in a copy of it (`copy`: how a copy is called). */
export const whereWords = (s: Status, copy = 'in a separate copy') =>
  s.project?.workspace?.mode === 'checkout' ? 'in your folder' : copy

/** What the phases both bars know say: the mark, the title and the chat button. A bar adds its own line under it. */
const PHASE = {
  approval: { mark: 'warn', title: () => 'Your agent waits for your OK', chat: 'Open chat' },
  asks: { mark: 'warn', title: () => 'Your agent is waiting for your answer', chat: 'Answer in the chat' },
  done: { mark: 'ok', title: () => "Your agent's part is done", chat: 'Open chat' },
  stalled: { mark: 'warn', title: () => 'Your agent stopped making progress', chat: 'Open chat' },
  waiting: { mark: 'live', title: (a: AgentRun) => `Your agent waits${waitsFor(a)}`, chat: 'Open chat' },
  unsent: { mark: 'dashed', title: () => 'Send the message in the chat', chat: 'Open chat' },
  starting: { mark: 'ring', title: () => 'Your agent is starting', chat: 'Open chat' },
  working: { mark: 'live', title: () => 'Your agent is working', chat: 'Open chat' },
} as const satisfies Record<string, { mark: BarMark; title: (a: AgentRun) => string; chat: string }>

/** The worker could not read the agent's chat: what it last said is old, and the bar says so instead of repeating it. */
function unreachableBar(host: Host, status: Status, a: AgentRun): AgentBarView {
  return phaseBar(host, status, a, 'stalled', {
    title: `Can't reach your agent's chat${a.last_activity_at ? ` · last heard ${when(a.last_activity_at)}` : ''}`,
  })
}

/** One bar of a phase both of them know: the table's words, with the bar's own `title`, `sub` and chat button. */
function phaseBar(
  host: Host,
  status: Status,
  a: AgentRun,
  phase: keyof typeof PHASE,
  own: { title?: string; sub?: ReactNode; chat?: string | false } = {},
): AgentBarView {
  const p = PHASE[phase]
  return {
    phase,
    mark: p.mark,
    title: own.title ?? p.title(a),
    sub: own.sub || undefined,
    acts: (
      <AgentControls
        host={host}
        agent={a}
        branch={status.project?.workspace?.branch}
        chat={own.chat === undefined ? p.chat : own.chat}
      />
    ),
  }
}

/**
 * The agent is not working and something is open for it: the next step, said in its bar, follows what it waits for. A
 * check going on makes it go on by itself; the person's own missing value is the secrets panel's; the chat only
 * where there is one to open.
 */
export function agentNudge(
  host: Host,
  s: Status,
  x: { lines: number; failedRun: boolean; agentRun: boolean; running: boolean; missing: number },
): { line: string; chat: boolean } | null {
  const a = s.agent
  const stuck = !!a && (a.state === 'waiting' || a.state === 'stalled')
  if (!stuck || !(x.lines > 0 || x.failedRun)) return null
  // A failed run of the agent's has the line's own voice (and its button): no second line beside it.
  if (x.agentRun) return null
  // The worker continues a waiting, done or check-noted agent when a check ends; a stalled one is not continued.
  if (x.running && a.state === 'waiting') return { line: 'Your agent goes on when the check ends.', chat: false }
  if (!x.lines && x.missing)
    return {
      line: 'The local run failed, and values are still missing: set them in Secrets & variables below, then check again.',
      chat: false,
    }
  return a.session_id && canOpenChat(host)
    ? { line: 'Your agent is not working on this. Tell it in the chat, or check again.', chat: true }
    : { line: 'Your agent is not working on this: check again.', chat: false }
}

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
  /** How many problems lock Deploy (`blockingCount`), whoever they are for. */
  locks: number
  /** How many of what it was asked are still there: the number the stopped and given-up notices say. */
  left: number
  /** The ones that lock Deploy and are an agent's to fix, that it was not asked. */
  others: string[]
  /** The page knows the person pressed Stop (`hub.stopped`); a stop by anything else is "Your agent stopped". */
  byYou: boolean
  folder?: string
  nudge: { line: string; chat: boolean } | null
  canAsk: boolean
  /** With ids, only those: they go to its chat at once. */
  ask: (only?: string[]) => void
  /** For the window: the working state's chat button says it as the window does. */
  float?: boolean
}): AgentBarView | null {
  const { host, status: s, now, replaced, engaged, asks, problems, folder, nudge, float } = x
  const a = s.agent
  if (replaced || !a) return null
  if (a.unreachable) return unreachableBar(host, s, a)
  const idle = a.last_activity_at ? now - Date.parse(a.last_activity_at) : 0
  const bar = (phase: keyof typeof PHASE, own?: Parameters<typeof phaseBar>[4]) => phaseBar(host, s, a, phase, own)
  const held = heldCall(a)
  if (held) return bar('approval', { sub: `It ${wantsTo(held)}.` })
  if (engaged || asks) {
    const note = [folder, nudge?.line].filter(Boolean).join(' ')
    if (asks) return bar('asks', { sub: a.question ?? 'Your agent has a question in its chat.' })
    if (a.state === 'waiting_for_you') return bar('done', { sub: a.question ?? note })
    if (a.state === 'stalled')
      return bar('stalled', {
        sub: [
          a.question ??
            `${a.last_activity_at ? `No progress for ${minutesLabel(idle)}.` : 'No progress.'} It may be stuck: ${a.session_id && canOpenChat(host) ? 'open its chat, or stop it' : 'stop it, or check again'}.`,
          note,
        ]
          .filter(Boolean)
          .join(' '),
        chat: nudge?.chat || (a.session_id && canOpenChat(host)) ? 'Open chat' : false,
      })
    if (a.state === 'waiting')
      return bar('waiting', {
        sub: [a.last_activity_at ? `waiting ${minutesLabel(idle)}.` : null, note].filter(Boolean).join(' '),
      })
    if (unsent(a)) return bar('unsent', { sub: [UNSENT, folder].filter(Boolean).join(' ') })
    if (a.state === 'starting')
      return bar('starting', {
        sub: [problems ? `Opening its chat with the ${plural(problems, 'problem')}.` : 'Opening its chat.', folder]
          .filter(Boolean)
          .join(' '),
      })
    const scoped = agentScope(s) ?? []
    return bar('working', {
      title: problems
        ? `Your agent is fixing ${plural(scoped.length || problems, 'problem')}`
        : 'Your agent is checking its fix',
      // One line, and not what it did last: the window's "Last" box says that.
      sub: `Your agent · ${minutesLabel(now - Date.parse(a.started_at))} so far · ${whereWords(s, 'in its own copy')}`,
      chat: float ? 'Talk to it in the chat' : 'Open chat',
    })
  }
  const { locks, left, others } = x
  const rest = others.length
    ? `${others.length === 1 ? 'Another problem still locks' : `${others.length} other problems still lock`} Deploy.`
    : `${plural(locks, 'problem')} left ${locks === 1 ? 'is' : 'are'} yours to fix.`
  // A chat that never started is said by the page's own notice ("The chat didn't start"): not twice.
  if (a.state === 'stopped' && !x.ready && !x.running && locks && !chatDidntStart(s))
    return {
      phase: 'stopped',
      mark: 'dashed',
      title: x.byYou ? 'You stopped your agent' : 'Your agent stopped',
      // The worker's own reason, when it gives one, alone.
      sub: a.note || (left ? `${plural(left, 'problem')} ${left === 1 ? 'is' : 'are'} still its to fix.` : rest),
      acts: null,
    }
  // It fixed what the person asked, and what they did not ask is still there: not a failure of the agent's.
  if (a.state === 'done' && !x.ready && !x.running && locks && !left)
    return {
      phase: 'done',
      mark: 'ok',
      title: 'Your agent fixed what you asked',
      sub: rest,
      acts: others.length ? (
        <Button variant="secondary" disabled={!x.canAsk} onClick={() => x.ask(others)}>
          {sendLabel(s, 'ready', `Ask your agent to fix ${others.length === 1 ? 'it' : 'them'}`)}
        </Button>
      ) : null,
    }
  if (a.state === 'done' && !x.ready && !x.running && locks)
    return {
      phase: 'gaveup',
      mark: 'warn',
      title: `Your agent couldn't fix ${plural(left, 'problem')}`,
      sub: 'It stopped before everything was fixed. Read what it tried in its chat, ask it to finish, or check again.',
      acts: (
        <span className="iii-cloud-agent-acts">
          {a.session_id && canOpenChat(host) ? (
            <Button variant="secondary" onClick={() => void openAgentChat(host, s)}>
              Read what it tried
            </Button>
          ) : null}
          <Button variant="secondary" disabled={!x.canAsk} onClick={() => x.ask()}>
            {sendLabel(s, 'ready', 'Ask your agent to finish')}
          </Button>
        </span>
      ),
    }
  return null
}

/** The kinds whose bar is about a failure, not about the check: a deployment that failed, or what is live. */
export const ofFailure = (kind: HandoffKind | undefined) => kind === 'deploy_fix' || kind === 'live_fix'

/** A failure's bar: your agent on it, its state, what it says or asks, its chat and Stop. */
export function failureBar(host: Host, status: Status, now: number): AgentBarView | null {
  const a = status.agent
  if (!a || !ofFailure(a.kind ?? status.handoff_brief?.kind)) return null
  if (a.unreachable) return unreachableBar(host, status, a)
  const bar = (phase: keyof typeof PHASE, own?: Parameters<typeof phaseBar>[4]) => phaseBar(host, status, a, phase, own)
  const held = heldCall(a)
  if (held) return bar('approval', { sub: `It ${wantsTo(held)}.` })
  if (agentAsks(status)) return bar('asks', { sub: a.question ?? 'It has a question in its chat.' })
  switch (a.state) {
    case 'starting':
      if (lostDraft(status))
        return {
          ...bar('unsent', {
            title: "Your agent's message waits in a chat this tab lost",
            sub: 'Open it again to send the message.',
            chat: 'Open it again',
          }),
          phase: 'lost',
        }
      if (unsent(a)) return bar('unsent', { sub: UNSENT })
      return bar('starting', { sub: 'Opening its chat with this failure.' })
    case 'working':
      return bar('working', {
        title: a.studying ? 'Your agent is reading this failure' : 'Your agent is fixing this failure',
        sub: `working ${minutesLabel(now - Date.parse(a.started_at))}, ${whereWords(status)}${a.current ? ` · ${a.current}` : ''}`,
      })
    case 'waiting':
      return bar('waiting')
    case 'waiting_for_you':
      return bar('done', { sub: a.question })
    case 'stalled':
      return bar('stalled', { sub: a.question ?? 'It may be stuck: open its chat, or stop it.' })
    default:
      return null
  }
}

/** The failed deployment's bar that stays on its page: only a phase the window does not show. */
export function inlineFailureBar(host: Host, status: Status, now: number): AgentBarView | null {
  const bar = failureBar(host, status, now)
  return bar && !isFloating(bar.phase) ? bar : null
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
