import { describe, expect, it } from 'vitest'
import {
  chatAccountOf,
  familyOf,
  type LimitWindowReading,
  mergeFamilies,
  paceOf,
  parseFamilies,
  readingNote,
  timeLeft,
  usedNow,
  windowAt,
  windowNote,
  windowSpoken,
} from './account-limits'
import type { TimeStyle } from './claude-accounts-words'

const HOUR = 3_600_000
const now = Date.parse('2026-12-25T12:00:00Z')
const style: TimeStyle = { now, timeZone: 'UTC', locale: 'en-US', hour24: true }

const answer = {
  contract: 1,
  harnesses: [
    {
      id: 'codex',
      name: 'Codex',
      runs: ['openai-codex', 'acp-codex'],
      default: 'a',
      accounts: [
        {
          id: 'a',
          name: 'Studio',
          usage: {
            as_of_ms: now - 10 * 60_000,
            plan: 'plus',
            windows: [
              {
                kind: 'five_hour',
                used_percent: 62.4,
                resets_at_ms: now + HOUR,
              },
              {
                kind: 'week',
                model: 'Opus',
                used_percent: 10,
                resets_at_ms: null,
              },
              { kind: 'month', used_percent: 1 },
              { kind: 'week' },
            ],
          },
        },
        { id: 'b', name: 'New', usage: null },
      ],
    },
    { id: 'antigravity', runs: ['antigravity'], accounts: [] },
  ],
}

const window = (patch: Partial<LimitWindowReading>): LimitWindowReading => ({
  kind: 'five_hour',
  label: '5 hours',
  usedPercent: 50,
  resetsAtMs: now + HOUR,
  resetSinceRead: false,
  ...patch,
})

describe('parseFamilies', () => {
  const [codex] = parseFamilies(answer)
  it('keeps what it can read, and makes up no figure', () => {
    expect(codex.accounts[0].plan).toBe('Plus')
    expect(codex.accounts[0].usage?.windows.map((w) => w.label)).toEqual([
      '5 hours',
      'This week · Opus',
    ])
    expect(codex.accounts[1].usage).toBeNull()
    for (const other of [null, {}, { harnesses: 'x' }, { harnesses: [null] }])
      expect(parseFamilies(other)).toEqual([])
  })

  it('finds the accounts a chat runs on, by harness or by provider', () => {
    const families = parseFamilies(answer)
    expect(familyOf(families, 'acp-codex')?.id).toBe('codex')
    expect(familyOf(families, 'openai-codex')?.id).toBe('codex')
    expect(familyOf(families, 'openai')).toBeNull()
    expect(familyOf(families, 'antigravity')).toBeNull()
    expect(familyOf(families, undefined)).toBeNull()
  })
})

it('names the plan of Claude Code as people do', () => {
  const [claude] = parseFamilies({
    harnesses: [
      {
        id: 'claude-code',
        accounts: [{ id: 'a', plan: 'max', tier: 'max_20x' }],
      },
    ],
  })
  expect(claude.accounts[0].plan).toBe('Max 20×')
})

describe('mergeFamilies', () => {
  const [codex] = parseFamilies(answer)
  const withUsage = (minutes: number) => ({
    ...codex,
    accounts: codex.accounts.map((account) => ({
      ...account,
      usage: account.usage && {
        ...account.usage,
        asOfMs: now - minutes * 60_000,
      },
    })),
  })
  it('takes the new list, and keeps figures that were read later', () => {
    const renamed = withUsage(5)
    renamed.accounts = [{ ...renamed.accounts[0], name: 'Renamed' }]
    const [merged] = mergeFamilies([withUsage(1)], [renamed])
    expect(merged.accounts.map(({ name }) => name)).toEqual(['Renamed'])
    expect(merged.accounts[0].usage?.asOfMs).toBe(now - 60_000)
  })

  it('keeps figures the new list has none for, unless it is signed out', () => {
    const none = (signedOut: boolean) => ({
      ...codex,
      accounts: codex.accounts.map((a) => ({ ...a, signedOut, usage: null })),
    })
    const known = withUsage(5)
    const usage = known.accounts[0].usage
    expect(usage).not.toBeNull()
    expect(mergeFamilies([known], [none(false)])[0].accounts[0].usage).toEqual(
      usage,
    )
    expect(mergeFamilies([known], [none(true)])[0].accounts[0].usage).toBeNull()
  })

  it('does not take an owner that is away for one without accounts', () => {
    const [away] = parseFamilies({
      harnesses: [
        { id: 'codex', accounts: [], error: { code: 'owner_unavailable' } },
      ],
    })
    expect(mergeFamilies([codex], [away])).toEqual([codex])
    const none = { ...away, failed: false }
    expect(mergeFamilies([codex], [none])).toEqual([none])
  })
})

it('knows the account a chat runs on: its own, its project’s, the default', () => {
  const [codex] = parseFamilies(answer)
  const project = { accounts: { codex: { mode: 'pinned', account_id: 'b' } } }
  const own = (metadata: unknown, pins: typeof project | null = project) =>
    chatAccountOf(codex, metadata, pins ?? undefined)
  expect(own({ accounts: { codex: 'a' } })).toBe('a')
  expect(own({ accounts: { codex: 'global' } })).toBeNull()
  expect(own({ accounts: { other: 'a' } })).toBe('b')
  expect(own({ account_in_use: 'b' }, null)).toBe('b')
  expect(own({ account_in_use: 'gone' }, null)).toBeNull()
  expect(own(undefined, null)).toBeNull()
  // iii's own loop picks no account but Claude Code's.
  expect(chatAccountOf(codex, {}, project, true)).toBeNull()

  const claude = { ...codex, id: 'claude-code' }
  const account = project.accounts.codex
  expect(chatAccountOf(claude, { claude_account: 'a' }, { account })).toBe('a')
  expect(chatAccountOf(claude, {}, { account })).toBe('b')
  expect(chatAccountOf(claude, {}, { account }, true)).toBe('b')
})

describe('a window', () => {
  it('is over once its reset has come, whoever says so', () => {
    const passed = windowAt(window({ resetsAtMs: now - HOUR }), now)
    // Not 0 %: it may have been used again since.
    expect(usedNow(passed)).toBeNull()
    expect(paceOf(passed, now)).toBeNull()
    expect(windowSpoken(passed, style)).toBe(
      '5 hours: unknown, Reset since the last reading',
    )
    for (const at of [now + HOUR, null])
      expect(usedNow(windowAt(window({ resetsAtMs: at }), now))).toBe(50)
  })

  it('says whether it is used faster than the time passes', () => {
    // Four of five hours have passed.
    expect(timeLeft(window({}), now)).toBe(20)
    expect(paceOf(window({ usedPercent: 95 }), now)).toBe('ahead')
    expect(paceOf(window({ usedPercent: 78 }), now)).toBe('on')
    expect(paceOf(window({ usedPercent: 20 }), now)).toBe('under')
    for (const unknown of [{ resetsAtMs: null }, { resetSinceRead: true }])
      expect(paceOf(window(unknown), now)).toBeNull()
  })

  it('is one sentence for whoever hears it', () => {
    expect(windowSpoken(window({}), style)).toBe(
      '5 hours: 50% used, 20% of the time left, Resets 13:00',
    )
    expect(windowNote(window({ resetSinceRead: true }), style)).toBe(
      'Reset since the last reading',
    )
    expect(windowNote(window({ resetsAtMs: null }), style)).toBeNull()
  })
})

describe('readingNote', () => {
  const note = (minutes: number, more = {}) =>
    readingNote(
      {
        id: 'a',
        name: 'A',
        plan: null,
        signedOut: false,
        usage: {
          asOfMs: now - minutes * 60_000,
          windows: [window({})],
          error: null,
          ...more,
        },
      },
      style,
    )
  it('says how old the figures are, and never 0 % for none', () => {
    expect(note(1)).toBeNull()
    expect(note(10)).toBe('Read 10 minutes ago.')
    expect(note(70)).toBe('Read an hour ago.')
    expect(note(300)).toBe('Read 5 hours ago.')
    expect(note(5 * 1440)).toBe('Read 5 days ago.')
    expect(note(10, { error: 'timeout' })).toBe(
      'Couldn’t be read just now; these are from 10 minutes ago.',
    )
    expect(note(0, { windows: [] })).toMatch(/^Unknown/)
    const none = {
      id: 'b',
      name: 'B',
      plan: null,
      signedOut: false,
      usage: null,
    }
    expect(readingNote(none, style)).toMatch(/^Unknown/)
    expect(readingNote(none, style, true)).toBe('Couldn’t be read just now.')
    expect(readingNote({ ...none, signedOut: true }, style)).toBe(
      'Not signed in.',
    )
    // No figures above it: no age of any either.
    expect(note(300, { windows: [], error: 'Try again later.' })).toBe(
      'Couldn’t be read: Try again later.',
    )
  })
})
