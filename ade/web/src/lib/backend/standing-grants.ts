/**
 * What already runs without asking in a chat because the person said
 * "always": the approval gate's grants for iii functions, the harness's own
 * for a chat with limits, and Claude Code's rules.
 */
import { functionRegistered } from '@/lib/function-presence'
import { getIiiClient } from '@/lib/iii-client'
import {
  getApprovalSettings,
  removeAlwaysAllow,
  removeApprovedAlways,
} from './approval-settings'

/** A chat whose grants are listed: this one, or a sub-agent's of it. */
export interface GrantChat {
  sessionId: string
  /** The sub-agent's name; absent for the chat itself. */
  subagent?: string
}

export interface StandingGrant {
  key: string
  /** The function, or the rule as its harness writes it. */
  rule: string
  /** What the rule lets through, in words. */
  plain?: string
  /** Taken back already, and still in force until the agent's next step. */
  removing?: boolean
  /** Absent for one that only its own file or settings can take back. */
  remove?: () => Promise<void>
}

export interface GrantGroup {
  key: string
  title: string
  /** Where it is kept and for how long. */
  note?: string
  grants: readonly StandingGrant[]
  /** Taking one out is safe only while no turn runs. */
  needsIdle?: boolean
  /** For a list that only goes away as a whole. */
  removeAll?: () => Promise<void>
}

type Json = Record<string, unknown>

const rows = (value: unknown): Json[] =>
  Array.isArray(value)
    ? value.filter(
        (row): row is Json =>
          row !== null && typeof row === 'object' && !Array.isArray(row),
      )
    : []
const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value : undefined

async function gateGroups(chat: GrantChat): Promise<GrantGroup[]> {
  const { approved_always, always_allow } = await getApprovalSettings(
    chat.sessionId,
  )
  const rows = (
    entries: typeof always_allow,
    remove: (entry: (typeof always_allow)[number]) => Promise<unknown>,
  ) =>
    entries.map((entry) => ({
      key: `${entry.namespace ?? ''}/${entry.function_id}`,
      rule: entry.function_id,
      plain: entry.namespace
        ? `Any arguments, in namespace ${entry.namespace}`
        : 'Any arguments',
      remove: async () => {
        await remove(entry)
      },
    }))
  const whose = chat.subagent ? `Sub-agent · ${chat.subagent}` : null
  const groups: GrantGroup[] = [
    {
      key: `gate:${chat.sessionId}`,
      title: whose ?? 'Functions in this conversation',
      note: 'In every permission mode, until you remove it.',
      // The gate writes the whole record again to take one out.
      needsIdle: true,
      grants: rows(approved_always, (entry) =>
        removeApprovedAlways(chat.sessionId, entry),
      ),
    },
    {
      key: `auto:${chat.sessionId}`,
      title: whose ? `${whose} · Auto mode` : 'Auto mode allowlist',
      note: 'Only while this conversation is in Auto mode. New ones start with the list in Settings.',
      grants: rows(always_allow, (entry) =>
        removeAlwaysAllow(chat.sessionId, entry.function_id, entry.namespace),
      ),
    },
  ]
  return groups.filter((group) => group.grants.length > 0)
}

async function limitsGroup(sessionId: string): Promise<GrantGroup | null> {
  const client = await getIiiClient()
  const reply = await client.call<{ always?: unknown } | null>(
    'harness::limits::get',
    { session_id: sessionId },
  )
  const always = Array.isArray(reply?.always)
    ? reply.always.filter((id): id is string => typeof id === 'string')
    : []
  if (always.length === 0) return null
  return {
    key: 'limits',
    title: 'Beyond this conversation’s limits',
    note: 'Kept for this conversation. They go away together.',
    grants: always.map((rule) => ({ key: rule, rule, plain: 'Any arguments' })),
    removeAll: async () => {
      await client.call('harness::limits::forget', { session_id: sessionId })
    },
  }
}

async function claudeGroups(sessionId: string): Promise<GrantGroup[]> {
  const client = await getIiiClient()
  const reply = await client.call<{ groups?: unknown } | null>(
    'claude-code::permissions::list',
    { session_id: sessionId },
  )
  return rows(reply?.groups).flatMap((group, index) => {
    const grants = rows(group.rules).flatMap((rule): StandingGrant[] => {
      const id = text(rule.id)
      const ruleText = text(rule.text)
      // A rule that denies or asks lets nothing through.
      if (!id || !ruleText || rule.behavior !== 'allow') return []
      return [
        {
          key: id,
          rule: ruleText,
          plain: text(rule.plain),
          ...(rule.state === 'removing' ? { removing: true } : {}),
          ...(group.removable === true
            ? {
                remove: async () => {
                  const done = await client.call<{ removed?: unknown } | null>(
                    'claude-code::permissions::remove',
                    { session_id: sessionId, id },
                  )
                  if (done?.removed !== true)
                    throw new Error('Claude Code did not remove this rule.')
                },
              }
            : {}),
        },
      ]
    })
    if (grants.length === 0) return []
    return [
      {
        key: `claude:${text(group.where) ?? index}`,
        title: ['Claude Code', text(group.title)].filter(Boolean).join(' · '),
        note: [
          text(group.subtitle),
          group.removable === true ? null : 'Change it in that file.',
        ]
          .filter(Boolean)
          .join('. '),
        grants,
      },
    ]
  })
}

export interface StandingGrants {
  groups: readonly GrantGroup[]
  /** A source that exists and could not be read: the list may be short. */
  incomplete: boolean
}

/** Every "always" in force for `chats`, the chat itself first. */
export async function listStandingGrants(
  chats: readonly GrantChat[],
  /** Claude Code runs the chat: its own rules let things through as well. */
  claudeCode: boolean,
): Promise<StandingGrants> {
  const own = chats[0]?.sessionId
  const has = (id: string) => functionRegistered(id).catch(() => false)
  const [gate, limits, claude] = await Promise.all([
    has('approval::get-settings'),
    has('harness::limits::get'),
    claudeCode && has('claude-code::permissions::list'),
  ])
  const reads = await Promise.allSettled([
    ...(gate ? chats.map((chat) => gateGroups(chat)) : []),
    ...(limits && own ? [limitsGroup(own)] : []),
    ...(claude && own ? [claudeGroups(own)] : []),
  ])
  return {
    groups: reads
      .flatMap((read) => (read.status === 'fulfilled' ? read.value : null))
      .filter((group): group is GrantGroup => group !== null),
    incomplete: reads.some((read) => read.status === 'rejected'),
  }
}
