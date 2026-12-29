import { describe, expect, it } from 'vitest'
import cases from '../../../../../harness/src/side_chat/consult/mask.cases.json'
import { masked, maskedOrNothing } from './mask'

describe('secrets in what is kept of a chat', () => {
  it.each(cases.masks)('masks $text', ({ text, secret }) => {
    const kept = masked(text)
    expect(kept).not.toContain(secret)
    expect(kept).toContain('[masked]')
    expect(masked(kept)).toBe(kept)
  })

  it.each(cases.leaves)('leaves %j', (text) => {
    expect(masked(text)).toBe(text)
  })

  it('keeps nothing when it fails', () => {
    const fails = () => {
      throw new RangeError('Maximum call stack size exceeded')
    }
    expect(maskedOrNothing('password hunter2-PASTED', fails)).toBeUndefined()
    expect(maskedOrNothing('water the beans')).toBe('water the beans')
  })

  // As long as a whole chat may be.
  it.each([
    ['a key that never ends', '-----BEGIN PRIVATE KEY-----', 'MIIE '],
    ['a name that never ends', '', 'a_'],
  ])('is quick on 256 kB of %s', (_name, start, part) => {
    const text = `${start}${part.repeat(260_000 / part.length)}=`
    const from = performance.now()
    const kept = masked(text)
    expect(performance.now() - from).toBeLessThan(1_000)
    expect(kept).not.toContain('MIIE')
  })

  it.each([
    'password: x token= key a1 ',
    '-----BEGIN PRIVATE KEY----- ',
    'curl -u ',
    'mysql x ',
    'a://',
    'a_',
    'a',
  ])('is quick on a long text of %j', (part) => {
    const text = part.repeat(200_000 / part.length)
    const from = performance.now()
    masked(text)
    expect(performance.now() - from).toBeLessThan(1_000)
  })
})
