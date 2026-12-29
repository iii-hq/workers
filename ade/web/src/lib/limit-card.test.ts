import { afterEach, describe, expect, it } from 'vitest'
import { usageFixture } from '@/stories/fixtures/claude-accounts-fixtures'
import type { Message, SystemMessage } from '@/types/chat'
import type { ClaudeAccount } from './backend/claude-accounts'
import {
  dismissLimit,
  lastTurnFailure,
  limitCardModel,
  limitDismissed,
  limitStands,
  resetLimitDismissalsForTests,
} from './limit-card'

const NOW = 1_800_000_000_000
const HOUR = 3_600_000
const usage = usageFixture(NOW)
const account = (id: string | null | undefined): ClaudeAccount | null =>
  usage.claude.accounts.find((a) => a.id === id) ?? null

function failure(
  extra: Partial<NonNullable<SystemMessage['failure']>>,
  id = 'f1',
): SystemMessage {
  return {
    id,
    role: 'system',
    kind: 'turn-failure',
    content: 'failed',
    createdAt: NOW,
    failure: extra,
  }
}

const user: Message = { id: 'u1', role: 'user', content: 'hi', createdAt: NOW }
const notice: Message = {
  id: 'n1',
  role: 'system',
  kind: 'notice',
  content: 'note',
  createdAt: NOW,
}

afterEach(() => resetLimitDismissalsForTests())

describe('lastTurnFailure', () => {
  it('finds the failure behind trailing notices only', () => {
    const f = failure({})
    expect(lastTurnFailure([user, f, notice])).toBe(f)
    expect(lastTurnFailure([f, user])).toBeNull()
    expect(lastTurnFailure([])).toBeNull()
  })
})

describe('limitCardModel', () => {
  const base = {
    sessionId: 's1',
    failure: null,
    idle: true,
    resolved: 'default',
    account,
    now: NOW,
  }

  it('shows for a turn that failed with llm.usage_limit, from its details', () => {
    const model = limitCardModel({
      ...base,
      failure: failure({
        usageLimit: {
          window: 'week',
          resetsAtMs: NOW + 5 * HOUR,
          account: 'personal',
        },
      }),
    })
    expect(model).toMatchObject({
      kind: 'failed',
      account: 'personal',
      window: 'week',
      resetsAtMs: NOW + 5 * HOUR,
      reset: false,
    })
  })

  it('turns a failed card to "reset" once its window reset, and drops a stale reading', () => {
    const failed = failure({
      usageLimit: {
        window: 'five_hour',
        resetsAtMs: NOW + HOUR,
        account: 'personal',
      },
    })
    const later = { ...base, now: NOW + HOUR + 1, resolved: 'personal' }
    expect(limitCardModel({ ...later, failure: failed })).toMatchObject({
      kind: 'failed',
      reset: true,
    })
    // Personal's reading still says 100 %, but its window reset since.
    expect(limitCardModel({ ...later, failure: null })).toBeNull()
  })

  it("fills a failure's missing window from the account's reading", () => {
    const model = limitCardModel({
      ...base,
      resolved: 'personal',
      failure: failure({
        usageLimit: { window: null, resetsAtMs: null, account: null },
      }),
    })
    expect(model).toMatchObject({
      kind: 'failed',
      account: 'personal',
      window: 'five_hour',
      resetsAtMs: NOW + HOUR,
    })
  })

  it('asks the harness record, where there is one, whether the limit is back', () => {
    const at = (
      failedUntil: number,
      record: Parameters<typeof limitCardModel>[0]['record'],
    ) =>
      limitCardModel({
        ...base,
        record,
        failure: failure({
          usageLimit: {
            window: 'week',
            resetsAtMs: failedUntil,
            account: 'personal',
          },
        }),
      })
    const stands = {
      reason: 'limit',
      trying: false,
      resetsAtMs: NOW + HOUR,
    } as const
    expect(at(NOW + HOUR, stands)).toMatchObject({ kind: 'failed', told: true })
    expect(at(NOW + HOUR, { ...stands, resetsAtMs: NOW })).toBeNull()
    // The answer starts: no card for the moment before the chat says so.
    expect(at(NOW + HOUR, { ...stands, trying: true })).toBeNull()
    // The failure named a time that was wrong, and the limit still holds: the
    // other accounts are needed most then.
    expect(at(NOW, { ...stands, resetsAtMs: null })).toMatchObject({
      told: true,
      reset: false,
    })
    expect(at(NOW, null)).toMatchObject({ told: false, reset: true })
    // It waits for its provider: that says nothing of a limit.
    const away = { ...stands, reason: 'provider_away' } as const
    expect(at(NOW, away)).toEqual(at(NOW, null))
    // The chat has no time, the account's reading has one: the card says it.
    expect(at(NOW + HOUR, { ...stands, resetsAtMs: null })).toMatchObject({
      told: false,
      resetsAtMs: NOW + HOUR,
      reset: false,
    })
    // A full reading of an idle chat is no failure the chat tells of, unless
    // the chat waits for that same moment.
    const reading = (resetsAtMs: number | null) =>
      limitCardModel({
        ...base,
        resolved: 'personal',
        record: resetsAtMs === null ? null : { ...stands, resetsAtMs },
      })
    expect(reading(null)).toMatchObject({ kind: 'reading', told: false })
    expect(reading(NOW + 2 * HOUR)).toMatchObject({ told: false })
    expect(reading(NOW + HOUR - 129)).toMatchObject({ told: true })
  })

  it('shows when idle on an account at 100 %, and not below it', () => {
    expect(limitCardModel({ ...base, resolved: 'personal' })).toMatchObject({
      kind: 'reading',
      account: 'personal',
      window: 'five_hour',
    })
    expect(limitCardModel(base)).toBeNull()
  })

  it('shows for a pin to a removed account', () => {
    expect(
      limitCardModel({ ...base, failure: failure({ unknownAccount: 'gone' }) }),
    ).toMatchObject({ kind: 'unknown', account: 'gone' })
  })

  it('hides while a turn runs', () => {
    expect(
      limitCardModel({
        ...base,
        idle: false,
        resolved: 'personal',
        failure: failure({
          usageLimit: { window: 'week', resetsAtMs: null, account: 'personal' },
        }),
      }),
    ).toBeNull()
  })

  it('ignores other failures', () => {
    expect(
      limitCardModel({ ...base, failure: failure({ summary: 'billing' }) }),
    ).toBeNull()
  })

  it("ignores another provider's usage limit after a switch to Claude Code", () => {
    const on = (provider: string): SystemMessage => ({
      ...failure({
        usageLimit: { window: null, resetsAtMs: NOW + HOUR, account: null },
      }),
      technicalDetails: { code: 'llm.usage_limit', provider },
    })
    expect(limitCardModel({ ...base, failure: on('antigravity') })).toBeNull()
    expect(
      limitCardModel({ ...base, failure: on('claude-code') }),
    ).toMatchObject({ kind: 'failed', account: 'default' })
  })
})

describe('dismissal', () => {
  it('stays put away until the reading changes', () => {
    const at = (pct: number) =>
      limitCardModel({
        sessionId: 's1',
        failure: null,
        idle: true,
        resolved: 'personal',
        now: NOW,
        account: (id) => {
          const a = account(id)
          if (!a?.usage?.fiveHour) return a
          return {
            ...a,
            usage: {
              ...a.usage,
              fiveHour: { ...a.usage.fiveHour, usedPercent: pct },
            },
          }
        },
      })
    const first = at(100)
    if (!first) throw new Error('no card')
    dismissLimit('s1', first.key)
    expect(limitDismissed('s1', first.key)).toBe(true)
    expect(limitDismissed('s2', first.key)).toBe(false)
    // The same reading again keeps it away…
    const same = at(100)
    expect(same && limitDismissed('s1', same.key)).toBe(true)
    // …a new reading (99.8 %, still full once rounded) brings it back.
    const next = at(99.8)
    expect(next).not.toBeNull()
    expect(next && limitDismissed('s1', next.key)).toBe(false)
  })
})

describe('limitStands', () => {
  it('asks for the person only where the chat stands at a limit that holds', () => {
    const now = 1_000
    const record = (patch: Partial<Parameters<typeof limitStands>[0]>) =>
      limitStands(
        {
          reason: 'limit',
          trying: false,
          state: 'off',
          resetsAtMs: null,
          ...patch,
        },
        now,
      )
    expect(limitStands(null, now)).toBe('holds')
    expect(record({})).toBe('holds')
    expect(record({ resetsAtMs: now + 1 })).toBe('holds')
    expect(record({ resetsAtMs: now })).toBe('back')
    expect(record({ state: 'gave_up', resetsAtMs: null })).toBe('holds')
    expect(record({ state: 'late', resetsAtMs: now - 1 })).toBe('back')
    // It carries on by itself: that counts, not the time.
    expect(record({ state: 'waiting', resetsAtMs: now - 1 })).toBe('waits')
    expect(record({ state: 'waiting', trying: true })).toBe('past')
    // Its provider is away, which passes; or a sign-in, which is the person's.
    const away = { reason: 'provider_away', state: 'waiting' } as const
    expect(record(away)).toBe('tries')
    expect(record({ ...away, trying: true })).toBe('tries')
    expect(record({ reason: 'provider_away' })).toBe('holds')
    expect(record({ reason: 'signed_out', state: 'waiting' })).toBe('holds')
  })
})
