import { describe, expect, it } from 'vitest'
import { errText, isFunctionNotFound, isUnanswered } from './errors'

describe('isFunctionNotFound', () => {
  it('recognises the engine code on the outer envelope', () => {
    expect(
      isFunctionNotFound({
        code: 'function_not_found',
        message: 'Function session::get not found in namespace default.',
      }),
    ).toBe(true)
  })

  it('recognises the code inside a handler-error wrapper, case-insensitively', () => {
    expect(
      isFunctionNotFound({
        code: 'invocation_failed',
        message:
          'handler error: {"code":"FUNCTION_NOT_FOUND","message":"Function x::y not found"}',
      }),
    ).toBe(true)
  })

  it('is false for every other failure shape', () => {
    expect(isFunctionNotFound({ code: 'timeout', message: 'timed out' })).toBe(
      false,
    )
    expect(isFunctionNotFound(new Error('function_not_found'))).toBe(false)
    expect(isFunctionNotFound('function_not_found')).toBe(false)
    expect(isFunctionNotFound(null)).toBe(false)
  })
})

describe('errText', () => {
  it('renders the wire error object a rejected call throws', () => {
    /* `String(err)` gives "[object Object]" here, which is the bug this
       exists to stop. */
    const wire = {
      code: 'function_not_found',
      message: 'Function directory::skills::create not found',
      stacktrace: null,
    }
    expect(errText(wire)).toBe(
      'function_not_found: Function directory::skills::create not found',
    )
    expect(errText(wire)).not.toContain('[object Object]')
  })

  it('unwraps a handler error nested inside the transport envelope', () => {
    expect(
      errText({
        code: 'invocation_failed',
        message:
          'handler error: {"code":"D214","message":"system prompt \\"test\\" already exists."}',
      }),
    ).toBe('D214: system prompt "test" already exists.')
  })

  it('drops transport-only codes that say nothing', () => {
    expect(errText({ code: 'invocation_failed', message: 'boom' })).toBe('boom')
  })

  it('strips the SDK "handler error: " prefix from a plain (non-JSON) handler string', () => {
    /* iii-directory's handler errors are prose, not JSON — `unwrap` finds no
       `{` to peel, so without the fix this renders
       "handler error: D214 invalid_input: …" with the prefix still attached. */
    expect(
      errText({
        code: 'invocation_failed',
        message:
          'handler error: D214 invalid_input: system prompt "x" already exists.',
      }),
    ).toBe('D214 invalid_input: system prompt "x" already exists.')
  })

  it('passes Errors and strings through untouched', () => {
    expect(errText(new Error('plain'))).toBe('plain')
    expect(errText('already text')).toBe('already text')
  })

  it('never yields [object Object] for an unrecognised object', () => {
    expect(errText({ weird: true })).toBe('{"weird":true}')
    const cyclic: Record<string, unknown> = {}
    cyclic.self = cyclic
    expect(errText(cyclic)).toBe('Unknown error')
  })
})

describe('isUnanswered', () => {
  it.each([
    ['TIMEOUT', true],
    ['invocation_stopped', true],
    ['invocation_error', true],
    ['invocation_failed', false],
    ['function_not_found', false],
  ])('%s: %s', (code, unanswered) => {
    expect(isUnanswered({ code, message: 'x' })).toBe(unanswered)
  })
})
