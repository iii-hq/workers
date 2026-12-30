/** What is a secret by its name or by how it looks: the worker's own words, and the ways a name is written. */
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import type { JsonValue } from '@iii-dev/native-ui'
import { describe, expect, it } from 'vitest'
import { readConfig } from '../src/model/config'
import { isHidden, says, WORDS } from '../src/model/secret'

const read = (path: string) => readFileSync(fileURLToPath(new URL(path, import.meta.url)), 'utf8')
const veil = read('../../src/veil.rs')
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
  ] as const)('are the worker’s own: %s', (mine, theirs) => {
    const all = listOf(theirs)
    expect(all.length).toBeGreaterThan(4)
    expect(WORDS[mine].split(' ')).toEqual(all)
  })
  it('begin a token as they do in the one list of its shapes', () => {
    const shapes = read('../../../crates/secret-shapes/src/lib.rs')
    const begins = [...shapes.matchAll(/\bkey\(\s*"\w+",\s*&\[([^\]]*)\]/g)]
    const all = new Set(begins.flatMap(([, of]) => [...of.matchAll(/"([^"]+)"/g)].map((m) => m[1])))
    expect(all.size).toBeGreaterThan(20)
    expect(WORDS.KINDS.split(' ')).toEqual([...all].sort())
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
  it.each([
    ...[
      'apiKeys.acme',
      'apiKeys.stage',
      'signing_keys.current',
      'auth.signingKeys',
      'auth.signingKeys.url',
      'tokens.ana',
    ],
    ...[
      'webhooks',
      'webhooks.github',
      'cookieKeys',
      'cookies.first',
      'clients.apiKeys',
      'secrets.region',
      'API_KEY_ACME',
    ],
    ...[
      'API_KEY_OLD',
      'signingkeys.acme',
      'apikeys',
      'dbpasswords.acme',
      'SIGNING_KEY_2',
      'accessKey.eu',
      'mail.password.first',
      'authTokens.ana',
      'keys.acme',
    ],
  ])('is a secret by any part of its path: %s', (name) => {
    expect(isHidden(name, LOCKED)).toBe(true)
    expect(isHidden(name, [LOCKED])).toBe(true)
    const [last, ...first] = name.split('.').reverse()
    if (first.length) expect(isHidden(first.reverse().join('.'), { [last]: LOCKED })).toBe(true)
  })
  it.each([
    ['tokens.ttl', '15m'],
    ['tokens.issuer', 'https://acme.example'],
    ['webhooks.path', '/in'],
    ['webhooks.enabled', 'true'],
    ['cookies.sameSite', 'lax'],
    ['cache.keys', 50_000],
    ['tokens.input', 8000],
    ['tokens.input', '8000'],
    ['max_tokens', 153_200],
    ['api_keys', 1200],
    ['tokens_in', 153_200],
    ['secrets_loaded', 1200],
    ['otp_sent2', 4100],
    ['token_total', 48_000],
    ['limits.apiKeys', 20],
    ['token.ttl', '15m'],
    ['hotkeys.save', 'ctrl-s'],
    ['apiKeySource', 'none-yet'],
    ['api_key_env_var', 'SHOP_KEY'],
    ['authHeader', 'x-api-key'],
    ['trace', '0b9e6a3e-2c4d-4e5f-8a9b-0c1d2e3f4a5b'],
    ['apiKey.header', 'X-Api-Key'],
    ['API_KEY_ID', 'key-2'],
    ['credentials.username', 'ana'],
    ['monkeys.first', 'Kong'],
    ['apiKeys.acme', ['$', '{ACME_KEY}'].join('')],
  ] as [string, JsonValue][])('and what is about it is shown: %s %s', (name, value) =>
    expect(isHidden(name, value)).toBe(false))
  // Whoever has the address has what it opens.
  it.each([
    'https://files.acme.example/a.png?sig=plainwords',
    'https://files.acme.example/a.png?se=2027-01-01&sp=r&sig=k7Qp%2BmXv',
    'https://acme.s3.example/a?X-Amz-Date=20261223&X-Amz-Signature=plainwords',
    'https://storage.example/a?X-Goog-Signature=plainwords#top',
    'https://cdn.acme.example/a?Expires=1&Signature=plainwords&Key-Pair-Id=K1',
    'https://acme.example/in?token=plainwords',
    'https://acme.example/in?page_token=plainwords',
    'https://acme.example/#access_token=plainwords',
    'amqps://queue.acme.example/jobs?a=1&amp;sig=plainwords',
    // Everything else that carries what lets somebody in.
    ...['key', 'api_key', 'apikey', 'X-Api-Key', 'code', 'invite_code', 'inviteCode', 'auth', 'x-auth', 'oauth'].map(
      (name) => `https://acme.example/in?a=1&${name}=plainwords`,
    ),
    ...['jwt', 'id.jwt', 'hmac', 'x-hmac', 'sign', 'x_sign'].map(
      (name) => `https://acme.example/in?${name}=plainwords`,
    ),
  ])('a signed address is hidden under any name: %s', (link) => {
    for (const name of ['image', 'queue', 'host', 'bucket', 'id', 'docs.url', 'name']) {
      expect([name, isHidden(name, link)]).toEqual([name, true])
      expect([name, isHidden(name, `pull ${link} now`)]).toEqual([name, true])
    }
  })
  it.each([
    'https://acme.example/a.png?size=2&design=flat',
    'https://acme.example/sig=1/a',
    'https://acme.example/a?sig=&b=1',
    'https://acme.example/a?config=main&signatures=on',
    'image?sig=plainwords',
    // A word that only ends in one of them, or goes on after it.
    ...['assign=me', 'campaign=spring', 'codes=2', 'design-size=2', 'keyword=shoes', 'author=ana', 'signed=yes'].map(
      (part) => `https://acme.example/a?${part}`,
    ),
    'https://acme.example/a?code=&key=&auth=&jwt=&hmac=&sign=',
    'https://acme.example/code=1/key=2',
  ])('and an address that isn’t signed is shown: %s', (link) => {
    for (const name of ['image', 'queue', 'host']) expect([name, isHidden(name, link)]).toEqual([name, false])
  })
  // One of the numbered ones is as secret as the only one, and what is about it is as plain.
  it.each([
    ...['db.password2', 'push.token2', 'push.secret1', 'PASSWORD2', 'dbPassword10', 'mypassword2', 'pass1', 'pwd3'],
    ...['apiKey2', 'api_key2', 'apikey2', 'signingKey3', 'tokens2.ana', 'apiKeys2.acme', 'webhookUrl2', 'key2'],
    ...['jwt2', 'session1', 'password2Old', 'mail.password2.first'],
  ])('is a secret with a number at its end: %s', (name) => expect(isHidden(name, LOCKED)).toBe(true))
  it.each([
    ['password_policy2', 12],
    ['tokenTtl2', '15m'],
    ['token.host2', 'db.internal'],
    ['tokens2', 8000],
    ['oauth2', 'made-up'],
    ['base64', 'made-up'],
    ['s3.bucket2', 'courier-files'],
    ['2', 'made-up'],
  ] as [string, JsonValue][])('and isn’t one for the number: %s %s', (name, value) =>
    expect(isHidden(name, value)).toBe(false))
  it('hides a number too, unless it is as short as any setting', () => {
    expect(isHidden('pin2', 4829)).toBe(true)
    expect(isHidden('password', 482_913_377)).toBe(true)
    expect(isHidden('pin', 4829)).toBe(true)
    expect(isHidden('apiKeys', { pin: 4829 })).toBe(true)
    // How many were sent is a number: a word there is what was.
    expect([isHidden('password_sent', LOCKED), isHidden('secrets_loaded', 'natal57')]).toEqual([true, true])
    expect(isHidden('password', 12)).toBe(false)
    expect(isHidden('token.length', 482_913_377)).toBe(false)
  })
  it('says more than its last word', () => {
    expect(says('tokenKey')).toBe('perhaps')
    expect(['cookieKey.old', 'jwtKeys', 'tokens'].map(says)).toEqual(['secret', 'secret', 'secret'])
    expect(['cookieKey2', 'jwtKeys2', 'tokens2'].map(says)).toEqual(['secret', 'secret', 'secret'])
    expect(['apiKeySource2', 'api_key_var1'].map(says)).toEqual(['nothing', 'nothing'])
  })
})
describe('a place or an id', () => {
  const PIECE = ['7f3k', '9x2m'].join('')
  it.each([
    ['db.host', `db-${PIECE}.internal`],
    ['db.host2', `db-${PIECE}.internal`],
    ['DB_HOSTNAME', `ep-cool-${PIECE}.eu-2.db.example`],
    ['bucket', `acme-courier-${PIECE}-uploads-for-all-of-them`],
    ['image', `acme/api:${PIECE}`],
    ['worker.image', `registry.example/acme/api:${PIECE}`],
    ['queue', `jobs-${PIECE}`],
    ['table', `orders_${PIECE}`],
    ['region', `eu-${PIECE}`],
    ['auth.client_id', `1234-${PIECE}.apps.example`],
    ['project_id', `prj_${PIECE}`],
    ['team_ids', [`team_${PIECE}`]],
    ['queue', `arn:aws:sqs:eu-1:123456789012:orders-of-courier-${PIECE}`],
    ['db.host', `10.12.13.14:5432`],
  ] as [string, JsonValue][])('is shown with a piece nobody writes by hand: %s', (name, value) =>
    expect(isHidden(name, value)).toBe(false))
  it.each([
    ['db.host', 'postgres://ana:made-up@db.acme.example/x'],
    ['db.host', 'db.acme.example;Password=made-up;'],
    ['bucket', `${'gh'}p_0a1b2c3d4e5f6a7b8c9d`],
    ['bot_id', `482913:${PIECE}-made-up-words`],
    ['queue', 'https://hooks.acme.example/services/T00/B00/made-up'],
    // Whatever is under these is one, and is called as its owner likes.
    ['secrets.region', LOCKED],
    ['apiKeys.host', LOCKED],
    // A session's id lets somebody in, and so may the one of a secret.
    ['shop.session_id', `4821-${PIECE}`],
    ['vault.secretId', `4821-${PIECE}`],
  ])('is hidden all the same where it lets somebody in: %s', (name, value) => expect(isHidden(name, value)).toBe(true))
  it.each([
    ['orders.primary_key', 'courier_id'],
    ['partitionKey', 'courier_id'],
    ['orders.partition_keys', ['courier_id', 'day']],
    ['sort_key', 'created_at'],
    ['cache_key', 'route:{id}'],
    ['cache_keys.route', 'route:{id}'],
    ['CACHE_KEY2', 'route:{id}'],
    ['routing_key', 'orders.created'],
    ['idempotencyKey', 'order_id'],
    ['foreign_key', 'orders.id'],
  ] as [string, JsonValue][])('and a key that opens nothing is shown: %s', (name, value) =>
    expect(isHidden(name, value)).toBe(false))
  it.each([
    ['cosmos.primary_key', ['k7Qp2mXv', '9RtB2cVn'].join('')],
    ['pager.routing_key', '0a9f3c5d7e1b2a4c6e8f0a9f3c5d7e1b'],
    ['secret.partition_key', LOCKED],
    ['cache_key.secret', LOCKED],
  ])('unless it looks like one that does: %s', (name, value) => expect(isHidden(name, value)).toBe(true))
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
    'Bearer made-up-words',
    'k7Qp2mXv9RtB2cVn',
    'acme:k7Qp2mXv9RtB2cVn',
  ])('hides itself under any name: %s', (value) => {
    // Also where the name is about one, and not of it.
    for (const name of ['note', 'header', 'push.signingKeyId']) expect(isHidden(name, value)).toBe(true)
  })
  it.each([
    'claude-3-5-sonnet-20241022',
    '7f0c2a31-5a64-4f0e-9d3f-2b1c0a9e8d7f',
    'https://acme.example/7f0c2a31-5a64-4f0e-9d3f-2b1c0a9e8d7f/in',
    'ghcr.io/acme/web@sha256:0a9f3c5d7e1b2a4c6e8f0a9f3c5d7e1b0a9f3c5d7e1b2a4c6e8f0a9f3c5d7e1b',
    'm5d.2xlarge',
    'utf8mb4_0900_ai_ci',
    '2026-12-23T15:04:05.000Z',
    '0 */6 * * *',
    'courier-eu-west-1.acme.example:5432',
    'X-Api-Key',
    '192.168.100.200',
    'Basic plan',
  ])('that is like any other is shown: %s', (value) => expect(isHidden('note', value)).toBe(false))
})

describe('the configuration of a worker', () => {
  it('gives no secret to be shown or changed', () => {
    const keys = ['push.signingKey', 'push.encryptionKey', 'push.accessKey', 'push.masterKey', 'pwd', 'webhookUrl']
    const fields = keys.map((key) => ({ key, value: LOCKED, draft: LOCKED, source: 'ui', editable: true }))
    const c = readConfig({ version: 1, workers: [{ name: 'api', fields }] })
    expect(c?.workers[0].fields.filter((f) => !f.hidden || f.editable).map((f) => f.key)).toEqual([])
  })
})
