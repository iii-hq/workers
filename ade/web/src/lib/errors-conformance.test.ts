import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { errText, toError } from './errors'

const srcRoot = fileURLToPath(new URL('..', import.meta.url))

/** What the names of a caught failure are here. */
const FAILURE = '(?:err|error|e|ex|cause|reason|failure|rejection)'
/** Text made from a failure by hand: `String(err)`, or its `.message` with a
 *  fallback that is no better. */
const BY_HAND = new RegExp(
  `\\bString\\(\\s*${FAILURE}\\s*\\)|\\b(${FAILURE})\\s+instanceof\\s+Error\\s*\\?\\s*\\1\\.message\\s*:\\s*\\1\\b`,
  'g',
)

describe('a failure is told by errText alone', () => {
  it('no source makes its own text from one', () => {
    const found = readdirSync(srcRoot, { recursive: true, encoding: 'utf8' })
      .filter(
        (file) =>
          /\.tsx?$/.test(file) &&
          !/\.(?:test|stories)\.tsx?$/.test(file) &&
          !/^(?:demo|stories)\//.test(file),
      )
      .flatMap((file) => {
        // Comments may name the mistake; only code makes it.
        const code = readFileSync(join(srcRoot, file), 'utf8')
          .replace(/\/\*[\s\S]*?\*\//g, '')
          .replace(/^\s*\/\/.*$/gm, '')
        return [...code.matchAll(BY_HAND)].map((hit) => `${file}: ${hit[0]}`)
      })
    expect(found).toEqual([])
  })

  it.each([
    [{ code: 'timeout', message: 'took too long' }, 'timeout: took too long'],
    [
      {
        code: 'invocation_failed',
        message: 'handler error: {"code":"D214","message":"no such chat"}',
      },
      'D214: no such chat',
    ],
    [{ error: { message: 'no such chat' } }, 'no such chat'],
    [{ code: 'timeout' }, 'The call failed (timeout)'],
    [{ code: 'invocation_failed' }, 'The call failed without saying why'],
    [
      {
        code: 'invocation_failed',
        message: 'handler error: [PERMISSION_DENIED] no access',
      },
      '[PERMISSION_DENIED] no access',
    ],
    [
      { stacktrace: 'at main', rows: [1] },
      'The call failed without saying why',
    ],
    [
      { status: 500, rows: [1] },
      'The call failed without saying why (status: 500)',
    ],
    [{}, 'The call failed without saying why'],
    [[{ a: 1 }], 'The call failed without saying why'],
    [new Error('offline'), 'offline'],
    ['offline', 'offline'],
    [undefined, 'Unknown error'],
  ])('%j reads %s', (failure, text) => {
    expect(errText(failure)).toBe(text)
    expect(toError(failure).message).toBe(text)
  })
})
