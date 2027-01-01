/** What counts as private: by the name of a column, and by what is in it. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { isSecretName, isSecretValue, personalOf, SECRET_KEYS } from '../src/private'

describe('a credential', () => {
  it('has the names that the harness keeps from a judge', () => {
    const judge = readFileSync(join(import.meta.dirname, '../../../harness/src/judge.rs'), 'utf8')
    const list = /const SECRET_KEYS: \[&str; \d+\] = \[([^\]]*)\]/.exec(judge)?.[1] ?? ''
    expect([...list.matchAll(/"([^"]+)"/g)].map((m) => m[1])).toEqual(SECRET_KEYS)
  })

  it('by its name, however it is written, and not a word that only looks like one', () => {
    for (const name of [
      'password',
      'password_hash',
      'stripe_api_key',
      'apiKey',
      'API-Key',
      'accessToken',
      'reset_token',
      'Pwd',
    ])
      expect(isSecretName(name), name).toBe(true)
    for (const name of ['author', 'tokens_used_total'.replace('tokens', 'tok'), 'key', 'secretary', 'country'])
      expect(isSecretName(name), name).toBe(false)
  })

  it('by what it is, under any name', () => {
    const made = (start: string) => `${start}a1B2c3D4e5F6g7H8`
    for (const value of [
      made('sk-'),
      made('ghp_'),
      made('xoxb-'),
      `AKIA${'ABCDEFGHIJKLMNOP'}`,
      `eyJ${'hbGciOi'}.eyJzdWIi.c2ln`,
      '$2b$12$abcdefghijklmnopqrstuv',
      '-----BEGIN RSA PRIVATE KEY-----',
      'postgres://shop:hunter2@db.acme.example/shop',
    ])
      expect(isSecretValue(value), value).toBe(true)
    for (const value of ['Portugal', 'https://acme.example/a@b', 'skirt-blue', '2026-12-30', 'eyJ']) {
      expect(isSecretValue(value), value).toBe(false)
    }
  })
})

describe('of a person', () => {
  it('by its name, in the words of the button', () => {
    const of = (name: string, value: unknown = 'x') => personalOf(name, [value])
    expect(of('customer_email')).toBe('email')
    expect(of('emailAddress')).toBe('email')
    expect(of('mobile', '912 000 000')).toBe('phone')
    expect(of('shipping_address')).toBe('address')
    expect(of('ip_address', '10.0.0.1')).toBe('IP address')
    expect(of('dob', '1990-01-01')).toBe('date of birth')
    expect(of('country')).toBeNull()
    expect(of('shipped')).toBeNull()
  })

  it('by what it is, under any name', () => {
    expect(personalOf('contact', [null, 'ana@acme.example'])).toBe('email')
    expect(personalOf('contact', ['+351 912 000 000'])).toBe('phone')
    expect(personalOf('day', ['2026-12-30'])).toBeNull()
    expect(personalOf('code', ['12345678901'])).toBeNull()
  })

  it('not a count of it, or whether there is one', () => {
    expect(personalOf('emails_sent', [12, 40])).toBeNull()
    expect(personalOf('email_verified', [true, null])).toBeNull()
    expect(personalOf('phone', [351_912_000_000])).toBe('phone')
    expect(personalOf('email', [null, null])).toBeNull()
  })
})
