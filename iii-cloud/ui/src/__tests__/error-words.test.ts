// The permanent invariant: nothing a person reads about an error speaks to the agent or shows an internal name.
// `worker-codes.json` lists every code the worker sends (a Rust test keeps it honest) with a sample message;
// `skills/plan-codes.md` lists every problem code with the fix the agent reads.
import { describe, expect, it } from 'vitest'
import planCodes from '../../../skills/plan-codes.md?raw'
import { failureWords, fixWords, isDatabaseVar, noteOnlyFix, plainDetail, plainMessage, runWords } from '../model'
import samples from './worker-codes.json'

const BAD = /`|::|harness|\bthe person\b|\bworktrees?\b|\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b/i
const BAD_WORDS = /`|::|harness|\bthe person\b|\bworktrees?\b/i
const UPPER = /\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b/

const planTable = planCodes
  .split('\n')
  .filter((l) => l.startsWith('| `'))
  .map((l) => {
    const cells = l
      .trim()
      .replace(/^\||\|$/g, '')
      .split('|')
      .map((c) => c.trim())
    return { code: cells[0].replace(/`/g, ''), fix: cells[cells.length - 1] }
  })

describe('every worker error code, in person words', () => {
  it('lists the codes', () => {
    expect(samples.length).toBeGreaterThan(80)
  })
  for (const { code, message } of samples) {
    for (const status of [undefined, 403, 422]) {
      it(`${code} ${status ?? ''} reads as a clean sentence: ${message.slice(0, 40)}`, () => {
        for (const m of [message, `${code}: ${message}`, `${message} (${code})`, '']) {
          const words = plainMessage({ code, message: m, status })
          expect(words.trim()).not.toBe('')
          // iii cloud's own sentence (it carries a status) may name a variable (API_KEY): never the code, nor the agent's words.
          expect(words).not.toMatch(status ? BAD_WORDS : BAD)
          expect(words).not.toContain(code)
          // A run's error reads through runWords, which may keep the run's own first line: clean too.
          if (!status) {
            const run = runWords({ code, message: m })
            expect(run).not.toMatch(BAD_WORDS)
            expect(run).not.toContain(code)
          }
        }
      })
    }
    it(`${code} has a clean detail`, () => {
      expect(plainDetail({ code }) ?? '').not.toMatch(BAD)
    })
  }

  it('keeps the sentence iii cloud sends with a refusal', () => {
    const e = { code: 'CLOUD_ERROR', message: 'Only an admin can change this. (FORBIDDEN)', status: 403 }
    expect(plainMessage(e)).toBe('Only an admin can change this.')
    expect(plainMessage({ ...e, status: 502 })).toBe('iii cloud had a problem. Try again in a moment.')
    expect(plainMessage({ ...e, status: undefined })).toBe('iii cloud had a problem. Try again in a moment.')
  })

  it('a worker or iii cloud code is a real answer, never a dropped connection', () => {
    expect(plainMessage({ code: 'RUN_TIMEOUT', message: 'The run passed 900 s.' })).toBe('The run passed 900 s.')
    expect(runWords({ code: 'RUN_TIMEOUT', message: 'The previous run is still stopping; check again.' })).toBe(
      'The previous run is still stopping; check again.',
    )
    const closed = { code: 'CONFLICT', message: 'Deployment #20 was closed by a newer one.' }
    expect(plainMessage({ ...closed, status: 409 })).toBe('Deployment #20 was closed by a newer one.')
    expect(plainMessage(closed)).not.toMatch(/dropped/)
    // A bare socket close is the dropped connection.
    expect(plainMessage({ code: 'ERROR', message: 'WebSocket connection closed' })).toMatch(/dropped/)
    // iii cloud failing on its side reads the same whatever its own words.
    expect(plainMessage({ code: 'SERVICE_UNAVAILABLE', message: 'Service Unavailable', status: 503 })).toBe(
      'iii cloud had a problem. Try again in a moment.',
    )
  })

  it('words the codes that had none', () => {
    const w = (code: string) => plainMessage({ code, message: '' })
    expect(w('CLOUD_UNREACHABLE')).toBe("Couldn't reach iii cloud from this machine. Check your connection.")
    expect(w('VAULT_UNAVAILABLE')).toMatch(/try again/i)
    expect(w('invocation_stopped')).toBe(
      'The iii cloud worker restarted while this ran. Look at this page before you try again.',
    )
    expect(w('ENGINE_CALL_FAILED')).toBe("Your agent's chat didn't answer. Try again, or open the full chat.")
    expect(w('GIT_IDENTITY_MISSING')).toContain('the separate copy')
    expect(plainDetail({ code: 'WORKTREE_PATH_TAKEN' })).toBe('Remove or rename that folder, then try again.')
  })
})

describe('what the page words by itself', () => {
  it("keeps a variable's name in iii cloud's own sentence, and the tool a message names out of it", () => {
    const own = { code: 'CLOUD_ERROR', message: 'SEARCH_WEIGHT_STARS must be a number. (HTTP 422)', status: 422 }
    expect(plainMessage(own)).toBe('SEARCH_WEIGHT_STARS must be a number.')
    expect(plainMessage({ code: 'INVALID_VALUE', message: 'SEARCH_WEIGHT_STARS must be a number.', status: 422 })).toBe(
      'SEARCH_WEIGHT_STARS must be a number.',
    )
    // an agent's words never pass, even with a status
    expect(plainMessage({ code: 'INVALID_VALUE', message: 'Run `iii::x` first', status: 422 })).toBe(
      'Something went wrong. Try again in a moment.',
    )
    expect(plainMessage({ code: 'TOOL_MISSING', message: '`git` is not installed' })).toBe(
      "A program this run needs isn't installed. Install it, then run again.",
    )
  })

  it('says a dropped connection may have finished, never the raw socket words', () => {
    const dropped =
      "The connection to this machine's iii cloud worker dropped. It may have finished: look before you try again."
    expect(plainMessage({ code: '', message: 'WebSocket connection closed' })).toBe(dropped)
    expect(plainMessage({ code: 'timeout', message: 'Invocation timed out' })).toBe(dropped)
    // a refusal that happens to say "closed" is not a dropped connection
    expect(plainMessage({ code: 'CLOUD_ERROR', message: 'This pull request is closed.', status: 409 })).toBe(
      'This pull request is closed.',
    )
  })

  it('names the folder a taken copy sits in, and is true about who merges where', () => {
    expect(
      plainMessage({ code: 'WORKTREE_PATH_TAKEN', message: '/home/p/app-copy exists and is not a worktree on x.' }),
    ).toBe('The folder for the separate copy of your code is already used by something else: /home/p/app-copy')
    for (const code of ['MERGE_CONFLICT', 'MERGE_IN_PROGRESS']) {
      const text = `${plainMessage({ code, message: '' })} ${plainDetail({ code })}`
      expect(text).not.toMatch(/\bthe person\b/i)
      expect(text).toMatch(/once a check has run/i)
    }
  })

  it('words a deploy failure without its code', () => {
    expect(failureWords({ worker: 'search', code: 'WORKERS_NOT_READY' })).toBe("search didn't connect in time")
    expect(failureWords({ worker: null, code: 'SOMETHING_NEW' })).toBe('something failed')
    expect(failureWords({ worker: 'api', code: 'SOMETHING_NEW' })).toBe('api failed')
    expect(failureWords({ worker: 'api', code: 'OOMKilled' })).toBe('api ran out of memory')
  })

  it("is a database by the worker's own rule", () => {
    for (const n of ['DATABASE_URL', 'APP_DB_URL', 'DATABASE_REPLICA_URL', 'POSTGRES_URL', 'PGURL', 'pg_url'])
      expect(isDatabaseVar(n), n).toBe(true)
    for (const n of ['DB_POOL_SIZE', 'POSTGRES_PASSWORD', 'PGHOST', 'API_KEY']) expect(isDatabaseVar(n), n).toBe(false)
  })
})

describe('the fix the person reads', () => {
  it('keeps `cloud:` whole when it cleans a fix', () => {
    expect(fixWords('INVALID_CLOUD_BLOCK', 'Edit the `cloud:` block at the issue line: keep only web.', 'person')).toBe(
      'Edit the `cloud:` block at the issue line: keep only web.',
    )
  })

  const codes = new Set([...planTable.map((r) => r.code), ...samples.map((s) => s.code)])
  const AGENT =
    /::|harness|\bthe person\b|\bworktrees?\b|\bverify:|\btool input\b|\bcall's input\b|\btell the person\b/i
  it('reads the whole table', () => {
    expect(planTable.length).toBeGreaterThan(90)
  })
  for (const { code, fix } of planTable) {
    for (const owner of ['agent', 'person', 'none'] as const) {
      it(`${code} (${owner}) shows no agent words`, () => {
        const text = fixWords(code, fix, owner, 'iii 0.26.0 here, the cloud runs 0.27.0')
        if (text === null) return
        expect(text.trim()).not.toBe('')
        expect(text).not.toMatch(AGENT)
        if (owner === 'agent') expect(text).not.toMatch(/\byou\b/i)
        for (const token of text.match(new RegExp(UPPER, 'g')) ?? [])
          expect(codes.has(token), `${token} in: ${text}`).toBe(false)
      })
    }
  }

  it('says how to get an iii new enough, and nothing when the one here is newer than iii cloud', () => {
    const words = (fix: string | null, title: string) => fixWords('LOCAL_ENGINE_VERSION', fix, 'person', title)
    expect(words('Blocks only when ...', 'iii 0.26.0 here, the cloud runs 0.27.1')).toBe(
      'Run `iii update` in a terminal, then check again.',
    )
    expect(words('Blocks only when ...', "iii can't be run here")).toContain('(iii binary)')
    expect(words(null, 'iii 0.28.0 here, the cloud runs 0.27.1')).toBeNull()
  })

  it('shows an agent row as what the agent does, with "tell the person" gone', () => {
    const text = fixWords(
      'GH_NOT_LOGGED_IN_X',
      'Edit the compose file: remove the setting. Tell the person to rotate it. Verify: `check` again.',
      'agent',
    )
    expect(text).toBe('Remove the setting.')
  })

  it('knows a note-only fix', () => {
    expect(noteOnlyFix('Note only: queue behavior differs in the cloud. Tell the person. No fix needed.')).toBe(true)
    expect(noteOnlyFix('Edit the compose file: remove it.')).toBe(false)
  })
})
