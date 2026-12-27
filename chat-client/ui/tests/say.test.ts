import { expect, test, vi } from 'vitest'

vi.mock('@iii-dev/console-ui/format', () => ({ errorMessage: (e: Error) => e.message }))
const { say } = await import('../src/say')

test('an error is said without its code', () => {
  expect(say(new Error('WRONG_CODE: This is not a recovery code.'))).toBe('This is not a recovery code.')
  expect(say(new Error('remote error (NOT_A_MEMBER): ask for a new invite'))).toBe('Ask for a new invite')
  expect(say(new Error('HTTP is off: try later'))).toBe('HTTP is off: try later')
})
