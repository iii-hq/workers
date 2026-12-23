/** What an error says of a change: surely a no, or nobody knows. The worker's own source says which codes there are. */

import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { isNo, isSilent } from '../src/model/became'
import { Refusal } from '../src/model/words'

/** What it answers with when it doesn't know either, or when something broke on the way. */
const OPEN = new Set([
  'CLOUD_ERROR',
  'CLOUD_UNREACHABLE',
  'CLOUD_UNREADABLE',
  'ENGINE_CALL_FAILED',
  'GH_FAILED',
  'INTERNAL',
  'MAY_BE_SET',
  'TOOL_TIMEOUT',
])
/** Where the functions this app asks for a change are, and what they stand on. */
const FILES = [
  ...[
    'api',
    'secret',
    'generate',
    'values',
    'promote',
    'handoff',
    'production',
    'connect',
    'place',
    'power',
    'project',
  ],
  ...['ctx', 'cloud', 'tool', 'bounded', 'error'],
]
/** Codes that say something else than how a change came out. */
const ELSE = new Set(['LOCAL_NOT_SAVED', 'FILE_CHANGED', 'NO_URL', 'AGENT_COPY'])
const SOURCE = new URL('../../src/', import.meta.url)

describe('what an error says of a change', () => {
  it('is known of every code the worker refuses with', () => {
    const codes = new Set<string>()
    for (const f of FILES) {
      const file = new URL(`${f}.rs`, SOURCE)
      expect(existsSync(file), f).toBe(true)
      const [code] = readFileSync(file, 'utf8').split('#[cfg(test)]\nmod tests')
      for (const [, a, b] of code.matchAll(
        /(?:(?:CloudError|WorkerError)::new|failed)\(\s*"([A-Z_]+)"|const [A-Z_]+: &str = "([A-Z]+_[A-Z_]+)"/g,
      ))
        codes.add(a ?? b)
    }
    codes.delete('IIICLOUD_SESSION')
    expect(codes.size).toBeGreaterThan(40)
    const unsaid = [...codes].filter((code) => !ELSE.has(code) && isNo({ code, message: 'x' }) === OPEN.has(code))
    expect(unsaid).toEqual([])
  })
  it('is a no only where iii cloud answered with one', () => {
    for (const [status, no] of [
      [400, true],
      [403, true],
      [409, true],
      [429, true],
      [408, false],
      [500, false],
      [502, false],
      [504, false],
    ] as const) {
      expect([status, isNo(new Refusal('ANY', 'x', status))]).toEqual([status, no])
      expect([status, isNo({ code: 'CLOUD_ERROR', message: `x (HTTP ${status})` })]).toEqual([status, no])
    }
  })
  it('leaves it open when nobody answered, and for a code nobody knows', () => {
    for (const code of ['timeout', 'connection_lost', 'CLOUD_UNREACHABLE', 'invocation_stopped'])
      expect([code, isNo({ code }), isSilent({ code })]).toEqual([code, false, true])
    for (const error of [{ code: 'SOMETHING_NEW' }, new Error('x'), null, 'x'])
      expect([isNo(error), isSilent(error)]).toEqual([false, false])
  })
  it('is a no where nothing left this device', () => {
    for (const code of ['not_connected', 'offline', 'denied', 'function_not_found']) expect(isNo({ code })).toBe(true)
  })
  it('knows a value that wasn’t saved from one the worker had no answer about', () => {
    const no = (message: string, status?: number) => isNo({ code: 'NOT_SAVED', message, status })
    expect(no('Names are in capitals.', 422)).toBe(true)
    expect(no("iii cloud didn't answer. Try again.")).toBe(false)
    expect(no("iii cloud didn't answer, and KEY was not saved. Try again.")).toBe(true)
  })
})

describe('what became of a change', () => {
  it('is decided in one place: nobody else sends, nor says that nobody answered', () => {
    const src = new URL('../src/', import.meta.url)
    const all = readdirSync(src, { recursive: true })
      .map(String)
      .filter((f) => /\.tsx?$/.test(f))
    const code = (f: string) => readFileSync(new URL(f, src), 'utf8').replace(/\/\*[\s\S]*?\*\/|^\s*\/\/.*$/gm, '')
    const where = (what: RegExp) => all.filter((f) => what.test(code(f))).sort()
    expect(where(/FN\.write,/)).toEqual(['change.ts'])
    expect(where(/idempotency_key/)).toEqual(['change.ts'])
    expect(where(/[Nn]o (clear )?answer about|[Nn]obody answered|may have gone through/)).toEqual(['change.ts'])
  })
})
