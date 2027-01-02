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

  const long = 'correct horse battery '.repeat(40)
  const longWord = 'c0rrect-h0rse-'.repeat(60)

  it.each([
    ['a long value in double quotes', `password: "${long}"`],
    ['a long value in single quotes', `password: '${long}'`],
    ['a long value with escaped quotes', `{\\"password\\": \\"${long}\\"}`],
    ['a value cut before its double quote', 'password = "correct horse batt'],
    ['a value cut before its single quote', "password = 'correct horse batt"],
    [
      'a long password in a web address',
      `https://ann:${longWord}@example.com/`,
    ],
    ['a long token in a web address', `https://${longWord}@example.com/`],
    ['a long token in another address', `ssh://${longWord}@example.com/`],
    [
      'a long password in a database address',
      `postgres://ann:${longWord}@db.example.com/app`,
    ],
  ])('masks all of %s', (_name, text) => {
    const kept = masked(text)
    expect(kept).toContain('[masked]')
    expect(kept).not.toMatch(/c[o0]rrect|h[o0]rse|batt/)
    expect(masked(kept)).toBe(kept)
  })

  it.each([
    'the password "field is empty, so I ran DB_PASSWORD=correcthorse npm start',
    'password: "see https://t0ken@host/x and token=correcthorse1',
    `the password "field" is empty, but 'so is this: token=correcthorse1`,
    `password "${'so it is '.repeat(80)}token=correcthorse1"`,
    `postgres://${'ann'.repeat(80)}:correcthorse@db.example.com/app`,
    '"cookie": "sid=correcthorse1; jwt=eyJhbGciOi.eyJzdWIiOi.c2lnbmF0"',
    'I set the password DB_PASSWORD=correcthorse',
    `password: 'one Bearer sk-12345678abcd pass='correcthorse1'`,
    `the password "${'so it is '.repeat(80)}DB_PASSWORD="correcthorse and more"`,
    `secret=one-two[masked]credentials='correcthorse1'`,
    'https://ann:p@correcthorse@example.com/x',
    'postgres://ann:p@correcthorse@db.example.com/app',
    'ssh://a-long-token-for-ann@correcthorse@example.com',
  ])('masks what stands further on in %j', (text) => {
    const kept = masked(text)
    expect(kept).not.toContain('correcthorse')
    expect(masked(kept)).toBe(kept)
  })

  it('masks up to the last @ of an address, not of the next one', () => {
    expect(
      masked('https://ann:p@ss@example.com/x, or ask ann@example.com'),
    ).toBe('https://[masked]example.com/x, or ask ann@example.com')
    expect(masked('see https://example.com/@ann, or ann@example.com')).toBe(
      'see https://example.com/@ann, or ann@example.com',
    )
  })

  it('stops at the end of the line when a quote is missing', () => {
    expect(masked('password = "correct horse\nwater the beans')).toBe(
      'password = [masked]\nwater the beans',
    )
  })

  it.each(['tcp', 'unix'])(
    'keeps nothing while a %s( address still shows its password',
    (kind) => {
      const address = (password: string) =>
        `connect ann:${password}@${kind}(db:3306)/app`
      expect(maskedOrNothing(address('hunter2'))).toBe(
        'connect [masked]db:3306)/app',
      )
      expect(maskedOrNothing(address(longWord))).toBeUndefined()
      expect(maskedOrNothing(address('hunt@er2'))).toBeUndefined()
      expect(maskedOrNothing(address("hunt'er2"))).toBeUndefined()
      expect(maskedOrNothing(`dial: a ${kind}(db:3306)`)).toBe(
        `dial: a ${kind}(db:3306)`,
      )
    },
  )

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
    ['backslashes', '\\'],
    ['apostrophes', "'"],
  ])('is quick on a value full of %s', (_name, part) => {
    const text = `password: "a${part.repeat(200_000)}b"`
    const from = performance.now()
    maskedOrNothing(text)
    expect(performance.now() - from).toBeLessThan(1_000)
  })

  it.each([
    'password: x token= key a1 ',
    '-----BEGIN PRIVATE KEY----- ',
    'curl -u ',
    'mysql x ',
    'a://',
    'https://a:',
    'password="',
    "password='",
    ':a',
    ':a@tcp(',
    'token=',
    'https://a@',
    '@a',
    'a_',
    'a',
  ])('is quick on a long text of %j', (part) => {
    const text = part.repeat(200_000 / part.length)
    const from = performance.now()
    maskedOrNothing(text)
    expect(performance.now() - from).toBeLessThan(1_000)
  })
})
