import { describe, expect, it } from 'vitest'
import { type FunctionCallRenderer, rawRedactor } from './host'

const hides = (key: string, claims = true): FunctionCallRenderer => ({
  id: key,
  isMatch: () => claims,
  tryRender: () => null,
  redactRaw: (value) => ({ ...(value as object), [key]: 'hidden' }),
})

describe('rawRedactor', () => {
  it('runs every renderer that claims the function, not only the first', () => {
    const redact = rawRedactor(
      [hides('token'), hides('other', false), hides('path')],
      'demo::call',
    )
    expect(redact?.({ token: 'a', path: 'b', other: 'c' })).toEqual({
      token: 'hidden',
      path: 'hidden',
      other: 'c',
    })
  })

  it('is absent when nobody claims it', () => {
    expect(rawRedactor([hides('token', false)], 'demo::call')).toBeUndefined()
  })
})
