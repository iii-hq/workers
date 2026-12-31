/**
 * A chat's goal (`/goal`): the harness starts turn after turn until a model
 * says it is met, the person stops it or a limit is reached. The harness owns
 * it; this page shows the copy it keeps in the session's metadata, and sends
 * the person's commands.
 */
import { parseProjectError } from '@/lib/backend/projects'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { formatElapsed } from '@/lib/relative-time'
import { newMessageId } from '@/lib/session-id'

const STATUSES = ['active', 'waiting', 'paused', 'met'] as const

export interface Goal {
  objective: string
  /** The message that set it. In the queue its text is the objective alone. */
  messageId?: string
  status: (typeof STATUSES)[number]
  turn: number
  maxTurns: number
  startedAt: number
  checks: number
  /** What the checks cost, as far as their providers say. */
  costUsd: number
  /** What the last check found. */
  found?: string
  /** Why it waits or is paused, as a code. */
  why?: string
  /** Why it isn't running, in the harness's words. */
  message?: string
}

const text = (value: unknown) =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined
const count = (value: unknown) =>
  typeof value === 'number' && Number.isFinite(value) ? value : 0

/** The goal of the chat `sessionId`. A fork copies its chat's metadata, and
 *  the goal in it stays the other chat's. */
export function goalOf(
  metadata: Record<string, unknown> | undefined,
  sessionId: string,
): Goal | null {
  const raw = metadata?.goal
  if (!raw || typeof raw !== 'object') return null
  const row = raw as Record<string, unknown>
  const status = STATUSES.find((known) => known === row.status)
  const objective = text(row.objective)
  if (row.session_id !== sessionId || !status || !objective) return null
  const check = (row.last_check ?? {}) as Record<string, unknown>
  return {
    objective,
    messageId: text(row.message_id),
    status,
    turn: count(row.turn),
    maxTurns: count(row.max_turns),
    startedAt: count(row.started_at),
    checks: count(row.checks),
    costUsd: count(row.cost_usd),
    found: text(check.reason),
    why: text(row.why),
    message: text(row.message),
  }
}

const TITLES: Record<Goal['status'], string> = {
  active: 'Pursuing goal',
  waiting: 'Goal waits for you',
  paused: 'Goal paused',
  // Nobody but a model checked it.
  met: 'The model says the goal is met',
}
const PAUSED: Record<string, string> = {
  usage_limit: 'Goal hit a usage limit',
  budget: 'Goal reached the budget of this chat',
}

/** The line about a goal. The titles are T3 Code's, where it has one. */
export function presentGoal(
  goal: Goal,
  working: boolean,
  now: number,
): { title: string; facts: string[]; line: string } {
  const { status, objective, checks, costUsd } = goal
  const facts = [`turn ${goal.turn} of ${goal.maxTurns}`]
  const ran = status === 'active' && now - goal.startedAt >= 60_000
  const elapsed = ran && formatElapsed(goal.startedAt, now)
  if (elapsed) facts.push(elapsed)
  if (checks > 0) facts.push(checks === 1 ? '1 check' : `${checks} checks`)
  if (costUsd > 0) {
    facts.push(costUsd < 0.01 ? 'under $0.01' : `$${costUsd.toFixed(2)}`)
  }
  return {
    title:
      status === 'active' && !working
        ? 'Goal set'
        : (status === 'paused' && PAUSED[goal.why ?? '']) || TITLES[status],
    facts,
    line:
      status === 'active'
        ? objective
        : (status === 'met' && goal.found) || goal.message || objective,
  }
}

/** The goal in one sentence, for a bare `/goal`. */
export function describeGoal(
  goal: Goal | null,
  working: boolean,
  now: number,
): string {
  if (!goal) return 'This chat has no goal. Write /goal and what to reach.'
  const { title, facts, line } = presentGoal(goal, working, now)
  const more = line === goal.objective ? '' : ` — ${line}`
  return `${title}, ${facts.join(', ')}: ${goal.objective}${more}`
}

/** Why no goal can start or go on, on an engine without `router::goal-check`. The
 *  harness would let it run one turn and pause it. */
export const NOBODY_CHECKS =
  'A goal needs a newer llm-router, which can check whether it is met.'

/** The words that change a goal. Any others say what to reach. */
export type GoalWord = 'pause' | 'resume' | 'clear'
export function goalWord(words: string): GoalWord | null {
  const word = words.trim().toLowerCase()
  return word === 'pause' || word === 'resume' || word === 'clear' ? word : null
}

/** Changes a chat's goal for the person, and answers how it stands then: null
 *  once it is over. Rejects with a sentence to show. */
export async function changeGoal(
  sessionId: string,
  word: GoalWord,
): Promise<Goal | null> {
  const client = await getIiiClient()
  try {
    const answer = await client.call<Record<string, unknown> | null>(
      'harness::send',
      {
        session_id: sessionId,
        message: `/goal ${word}`,
        idempotency_key: newMessageId(),
      },
    )
    return goalOf(answer ?? undefined, sessionId)
  } catch (error) {
    const refused = parseProjectError(error)
    // The harness wrote a refusal for the person.
    if (refused?.code === 'goal_refused' && refused.message) {
      throw new Error(refused.message)
    }
    throw new Error(`/goal ${word} failed: ${errText(error)}`)
  }
}
