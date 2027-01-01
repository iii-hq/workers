/**
 * How much of a plan is used, for `/usage-limits`: the harness's one contract
 * for the accounts of every agent (`harness::accounts::list`), read and worded.
 * The pace rules are T3 Code's (`packages/shared/src/usageLimits.ts`).
 */
import type { UsageLimit } from '@/lib/backend/claude-accounts'
import { type ChatProject, parseProjectAccount } from '@/lib/backend/projects'
import {
  claudePlan,
  FIVE_HOURS,
  percent,
  RESET_SINCE_READ,
  resetCompact,
  THIS_WEEK,
  type TimeStyle,
} from '@/lib/claude-accounts-words'
import type { IiiClient } from '@/lib/iii-client'

export const ACCOUNTS_LIST_FUNCTION_ID = 'harness::accounts::list'
export const ACCOUNTS_USAGE_FUNCTION_ID = 'harness::accounts::usage::read'

const CLAUDE_CODE = 'claude-code'
/** A little longer than the harness gives an account's owner (25 s). */
const READ_TIMEOUT_MS = 30_000

const HOUR = 3_600_000
const LENGTH_MS = { five_hour: 5 * HOUR, week: 7 * 24 * HOUR } as const

export interface LimitWindowReading extends UsageLimit {
  kind: keyof typeof LENGTH_MS
  /** "5 hours", "This week · Opus", "Gemini · This week". */
  label: string
}

export interface AccountLimits {
  id: string
  name: string
  plan: string | null
  signedOut: boolean
  /** Null: nobody has read its figures yet, or there are none to tell. */
  usage: {
    asOfMs: number
    windows: LimitWindowReading[]
    /** The latest reading failed: these are the last good figures. */
    error: string | null
  } | null
}

/** One kind of account: Claude Code's, Codex's. */
export interface AccountFamily {
  id: string
  name: string
  /** The worker that answers for it. */
  owner: string | null
  /** The harnesses, and iii's providers, that run on it. */
  runs: string[]
  defaultAccount: string | null
  accounts: AccountLimits[]
  /** Its owner didn't answer: that it has no accounts then says nothing. */
  failed: boolean
}

type Raw = Record<string, unknown>
const record = (value: unknown): Raw =>
  value && typeof value === 'object' ? (value as Raw) : {}
const rows = (value: unknown): Raw[] =>
  Array.isArray(value) ? value.map(record) : []
const word = (value: unknown): string | null =>
  typeof value === 'string' && value !== '' ? value : null
const num = (value: unknown): number | null =>
  typeof value === 'number' && Number.isFinite(value) ? value : null

function parseWindow(raw: Raw): LimitWindowReading | null {
  const kind = raw.kind
  const usedPercent = num(raw.used_percent)
  if ((kind !== 'five_hour' && kind !== 'week') || usedPercent === null)
    return null
  const length = kind === 'week' ? THIS_WEEK : FIVE_HOURS
  const group = word(record(raw.group).name)
  const model = word(raw.model)
  return {
    kind,
    label: [group, length, model].filter(Boolean).join(' · '),
    usedPercent,
    resetsAtMs: num(raw.resets_at_ms),
    resetSinceRead: raw.reset_since_read === true,
  }
}

function parseUsage(raw: unknown): AccountLimits['usage'] {
  const usage = record(raw)
  const asOfMs = num(usage.as_of_ms)
  if (asOfMs === null) return null
  return {
    asOfMs,
    windows: rows(usage.windows).flatMap((window) => parseWindow(window) ?? []),
    error: word(record(usage.error).message),
  }
}

function planOf(family: string, account: Raw): string | null {
  const plan = word(account.plan) ?? word(record(account.usage).plan)
  if (family === CLAUDE_CODE) return claudePlan(plan, word(account.tier))
  return plan && plan.charAt(0).toUpperCase() + plan.slice(1)
}

export function parseFamilies(answer: unknown): AccountFamily[] {
  return rows(record(answer).harnesses).flatMap((family) => {
    const id = word(family.id)
    if (!id) return []
    const runs = Array.isArray(family.runs) ? family.runs : []
    return [
      {
        id,
        name: word(family.name) ?? id,
        owner: word(family.owner),
        runs: runs.filter((run) => typeof run === 'string'),
        defaultAccount: word(family.default),
        failed: word(record(family.error).code) !== null,
        accounts: rows(family.accounts).flatMap((account) => {
          const accountId = word(account.id)
          if (!accountId) return []
          return [
            {
              id: accountId,
              name: word(account.name) ?? accountId,
              plan: planOf(id, account),
              signedOut: account.state === 'signed_out',
              usage: parseUsage(account.usage),
            },
          ]
        }),
      },
    ]
  })
}

export async function readFamilies(
  client: IiiClient,
): Promise<AccountFamily[]> {
  return parseFamilies(
    await client.call(ACCOUNTS_LIST_FUNCTION_ID, {}, { timeoutMs: 15_000 }),
  )
}

/** The figures of `family`'s accounts, read just now where their worker reads
 *  them that often. One that the answer
 *  leaves out is no figure of it. */
export async function readUsageNow(
  client: IiiClient,
  family: AccountFamily,
): Promise<ReadonlyMap<string, AccountLimits['usage']>> {
  const answer = await client.call(
    ACCOUNTS_USAGE_FUNCTION_ID,
    { harness: family.id, refresh: true },
    { timeoutMs: READ_TIMEOUT_MS },
  )
  const read = rows(record(answer).harnesses).find((h) => h.id === family.id)
  const usage = new Map(
    rows(read?.accounts).flatMap((account) => {
      const id = word(account.id)
      return id ? [[id, parseUsage(account.usage)] as const] : []
    }),
  )
  return usage
}

/** `family` as it is now, with `usage` read for its accounts. One that signed
 *  out meanwhile has none. */
export function withUsage(
  family: AccountFamily,
  usage: ReadonlyMap<string, AccountLimits['usage']>,
): AccountFamily {
  return {
    ...family,
    accounts: family.accounts.map((account) => ({
      ...account,
      usage: account.signedOut ? null : (usage.get(account.id) ?? null),
    })),
  }
}

/** `next` with what `known` has and it can't: figures read later, and the accounts
 *  of an owner that didn't answer just now. */
export function mergeFamilies(
  known: readonly AccountFamily[],
  next: readonly AccountFamily[],
): AccountFamily[] {
  return next.map((family) => {
    const before = known.find(({ id }) => id === family.id)
    if (!before) return family
    if (family.failed && family.accounts.length === 0) return before
    return {
      ...family,
      accounts: family.accounts.map((account) => {
        const old = before.accounts.find(({ id }) => id === account.id)?.usage
        // No figures now take none away: the last ones keep their age. Signed
        // out, an account has none.
        const keep = account.usage
          ? old && old.asOfMs > account.usage.asOfMs
          : old && !account.signedOut
        return keep ? { ...account, usage: old ?? null } : account
      }),
    }
  })
}

/**
 * The account of `family` a chat runs on, as the harness picks it
 * (`resolve_turn`): its own choice, its project's, then the one its agent runs
 * on already. Null: the family's default. Claude Code has keys of its own.
 * `iiiLoop`: iii runs the chat itself, and there it picks an account for Claude
 * Code alone; every other provider goes by its default.
 */
export function chatAccountOf(
  family: AccountFamily,
  metadata: unknown,
  project: Pick<ChatProject, 'account' | 'accounts'> | undefined,
  iiiLoop = false,
): string | null {
  const meta = record(metadata)
  const claude = family.id === CLAUDE_CODE
  if (iiiLoop && !claude) return null
  const choice = word(
    claude ? meta.claude_account : record(meta.accounts)[family.id],
  )
  if (choice) return choice === 'global' ? null : choice
  const pin = parseProjectAccount(
    claude ? project?.account : record(project?.accounts)[family.id],
  )
  if (pin.mode === 'pinned') return pin.account_id
  const inUse = word(meta.account_in_use)
  return family.accounts.some(({ id }) => id === inUse) ? inUse : null
}

/** Whether `next` only stands in for `shown`: while the worker of an agent's
 *  accounts is away, tmux says what it knows itself, one account of its own. */
export function standsIn(next: AccountFamily, shown: AccountFamily): boolean {
  return next.owner === 'tmux' && shown.owner !== 'tmux'
}

/** What a chat runs on: iii's loop goes by the provider, any other by itself. */
export function familyOf(
  families: readonly AccountFamily[],
  runsOn: string | null | undefined,
): AccountFamily | null {
  if (!runsOn) return null
  const family = families.find(({ runs }) => runs.includes(runsOn))
  return family && family.accounts.length > 0 ? family : null
}

/** The window as it stands now: once its reset has come, what was read is over. */
export function windowAt(
  window: LimitWindowReading,
  now: number,
): LimitWindowReading {
  const over = window.resetsAtMs !== null && window.resetsAtMs <= now
  return over ? { ...window, resetSinceRead: true } : window
}

/** How much is used, in whole percent; null when nobody has read it since the
 *  window began anew: it may have been used again. */
export function usedNow(window: LimitWindowReading): number | null {
  return window.resetSinceRead ? null : percent(window.usedPercent)
}

/** How much of the window is still ahead, 0 to 100; null without its reset. */
export function timeLeft(
  window: LimitWindowReading,
  now: number,
): number | null {
  if (window.resetsAtMs === null || window.resetSinceRead) return null
  const left = (window.resetsAtMs - now) / LENGTH_MS[window.kind]
  return Math.round(Math.max(0, Math.min(1, left)) * 100)
}

export type LimitPace = 'ahead' | 'on' | 'under'

export const PACE_WORDS: Record<LimitPace, string> = {
  ahead: 'Used faster than the time passes',
  on: 'Used about as fast as the time passes',
  under: 'Used slower than the time passes',
}

export function paceOf(
  window: LimitWindowReading,
  now: number,
): LimitPace | null {
  const left = timeLeft(window, now)
  if (left === null) return null
  const gap = window.usedPercent - (100 - left)
  return gap > 5 ? 'ahead' : gap < -5 ? 'under' : 'on'
}

/** "Resets 16:40", or that it has since the reading; null without a time. */
export function windowNote(
  window: LimitWindowReading,
  style: TimeStyle,
): string | null {
  if (window.resetSinceRead) return RESET_SINCE_READ
  if (window.resetsAtMs === null) return null
  return `Resets ${resetCompact(window.resetsAtMs, style)}`
}

/** The whole row as one sentence, for whoever hears it. */
export function windowSpoken(
  window: LimitWindowReading,
  style: TimeStyle,
): string {
  const left = timeLeft(window, style.now)
  const used = usedNow(window)
  return [
    `${window.label}: ${used === null ? 'unknown' : `${used}% used`}`,
    left === null ? null : `${left}% of the time left`,
    windowNote(window, style),
  ]
    .filter(Boolean)
    .join(', ')
}

const OLD_MS = 2 * 60_000

const FAILED = 'Couldn’t be read just now'

/** What has to stand beside an account's figures: how old they are, or why there
 *  are none. `failed`: the reading somebody just asked for didn't come. */
export function readingNote(
  account: AccountLimits,
  style: TimeStyle,
  failed = false,
): string | null {
  const { usage } = account
  if (!usage?.windows.length) {
    if (account.signedOut) return 'Not signed in.'
    if (usage?.error) return `Couldn’t be read: ${usage.error}`
    if (failed) return `${FAILED}.`
    return usage
      ? 'Unknown: its provider names none.'
      : 'Unknown: nobody has read its limits yet.'
  }
  const old = style.now - usage.asOfMs >= OLD_MS
  const minutes = Math.floor((style.now - usage.asOfMs) / 60_000)
  const age =
    minutes < 60
      ? `${minutes} minutes ago`
      : minutes < 120
        ? 'an hour ago'
        : minutes < 48 * 60
          ? `${Math.floor(minutes / 60)} hours ago`
          : `${Math.floor(minutes / 1440)} days ago`
  if (usage.error || failed)
    return `${FAILED}${old ? `; these are from ${age}` : ''}.`
  return old ? `Read ${age}.` : null
}
