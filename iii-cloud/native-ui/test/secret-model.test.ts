/** What is a secret by its name or by how it looks: the worker's own words, and the ways a name is written. */
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import type { JsonValue } from '@iii-dev/native-ui'
import { describe, expect, it } from 'vitest'
import { readConfig } from '../src/model/config'
import { isHidden, says, WORDS } from '../src/model/secret'

const veil = readFileSync(fileURLToPath(new URL('../../src/veil.rs', import.meta.url)), 'utf8')
/** The words of a list of the worker's, by what stands before it. */
function listOf(before: string): string[] {
  const at = veil.indexOf(before)
  expect(at, before).toBeGreaterThan(0)
  const open = veil.indexOf('[', at + before.length)
  return [...veil.slice(open, veil.indexOf(']', open)).matchAll(/"([^"]*)"/g)].map((m) => m[1])
}

describe('the words that say a secret', () => {
  it.each([
    ['LAST', 'const LAST: &[&str] ='],
    ['SECRET', 'const SECRET: &[&str] ='],
    ['KEYS', 'const KEYS: &[&str] ='],
    ['PERHAPS', 'const PERHAPS: &[&str] ='],
    ['ENDS', 'let ends = |w: &str| {'],
    ['COMMON', 'const WORDS: &[&str] ='],
    ['KINDS', 'const KINDS: &[&str] ='],
  ] as const)('are the worker’s own: %s', (mine, theirs) => {
    const all = listOf(theirs)
    expect(all.length).toBeGreaterThan(4)
    expect(WORDS[mine].split(' ')).toEqual(all)
  })
  it('and a few that the worker hides elsewhere, none of them twice', () => {
    const theirs = new Set([...listOf('const SECRET: &[&str] ='), ...listOf('const PERHAPS: &[&str] =')])
    expect(WORDS.MORE.split(' ').filter((w) => theirs.has(w))).toEqual([])
  })
})

const LOCKED = 'made-up-words'
describe('a name', () => {
  it.each([
    ...['signingKey', 'encryptionKey', 'accessKey', 'masterKey', 'privateKey', 'apiKey', 'secretKey', 'sharedKey'],
    ...['signing_key', 'SIGNING_KEY', 'push.signing-key', 'signingkey', 'encryptionkey', 'webhook.signingKey'],
    ...['dsn', 'smtpPass', 'pwd', 'dbPwd', 'auth', 'bearer', 'jwt', 'credentials', 'token', 'password', 'authToken'],
    ...['webhookUrl', 'webhook_url', 'WEBHOOK_URL', 'slack.hookUrl', 'webhook', 'cookie', 'key', 'push.key', 'session'],
  ])('%s hides what is under it', (name) => expect(isHidden(name, LOCKED)).toBe(true))
  it.each([
    ['push.signingKeyId', 'key-2'],
    ['tokenTtl', '15m'],
    ['password_min_length', 12],
    ['max_tokens', 8000],
    ['max_token', 8000],
    ['session.adapter', 'file-based'],
    ['session.adapter', 'redis'],
    ['auth', 'none'],
    ['auth', false],
    ['webhook.enabled', true],
    ['webhook.path', '/in'],
    ['keyboard', 'azerty'],
    ['monkey', 'Kong'],
    ['shipping', 'by-hand'],
    ['author', 'Ana'],
    ['url', 'https://acme.example/webhooks/stripe'],
    ['image', 'ghcr.io/acme/web:1.4.2'],
    ['id', '7f0c2a31-5a64-4f0e-9d3f-2b1c0a9e8d7f'],
    ['password', ''],
    ['password', ['$', '{DB_PASSWORD}'].join('')],
  ] as [string, JsonValue][])('%s shows %s', (name, value) => expect(isHidden(name, value)).toBe(false))
  it('is taken with the one around it', () => {
    expect(isHidden('mail', { signingKey: LOCKED, host: 'mail.acme.example' })).toBe(true)
    expect(isHidden('credentials', { user: 'ana', value: LOCKED })).toBe(true)
    expect(isHidden('mail', { host: 'mail.acme.example', port: 587 })).toBe(false)
  })
  it('hides a number too, unless it is as short as any setting', () => {
    expect(isHidden('password', 482_913_377)).toBe(true)
    expect(isHidden('token.length', 482_913_377)).toBe(false)
  })
  it('says more than its last word', () => expect(says('tokenKey')).toBe('perhaps'))
})
describe('a value', () => {
  it.each([
    'postgres://ana:made-up@db.acme.example/x',
    'https://acme.example/in?token=made-up',
    'Host=db.acme.example;Password=made-up;',
    'https://hooks.acme.example/services/T00/B00/made-up',
    'https://chat.acme.example/api/webhooks/1234/made-up',
    `${'gh'}p_0a1b2c3d4e5f6a7b8c9d`,
    '0a9f3c5d7e1b2a4c6e8f0a9f3c5d7e1b',
  ])('hides itself under any name: %s', (value) => expect(isHidden('note', value)).toBe(true))
})

describe('the configuration of a worker', () => {
  it('gives no secret to be shown or changed', () => {
    const keys = ['push.signingKey', 'push.encryptionKey', 'push.accessKey', 'push.masterKey', 'pwd', 'webhookUrl']
    const fields = keys.map((key) => ({ key, value: LOCKED, draft: LOCKED, source: 'ui', editable: true }))
    const c = readConfig({ version: 1, workers: [{ name: 'api', fields }] })
    expect(c?.workers[0].fields.filter((f) => !f.hidden || f.editable).map((f) => f.key)).toEqual([])
  })
})
