import { describe, expect, it } from 'vitest'
import { masked, maskedOrNothing } from './mask'

// The cases of `harness/src/side_chat/consult/mask.rs`.
describe('secrets in what is kept of a chat', () => {
  it.each([
    ['use password hunter2-PASTED', 'hunter2-PASTED'],
    ['a senha é abc123xyz, ok?', 'abc123xyz'],
    [
      "curl -H 'Authorization: Bearer TOKEN-IN-COMMAND' https://x",
      'TOKEN-IN-COMMAND',
    ],
    ['export STRIPE_SECRET="correct horse"', 'correct horse'],
    ['{"apiKey": "abcd-efgh-ijkl"}', 'abcd-efgh-ijkl'],
    ['{\\"token\\": \\"a1b2c3d4\\"}', 'a1b2c3d4'],
    ['DB_PASSWORD=s3cr3tpass npm start', 's3cr3tpass'],
    ['DB_PASSWORD=correcthorse npm start', 'correcthorse'],
    ['PGPASS=s3cr3tpass psql shop', 's3cr3tpass'],
    ['DB_PWD=s3cr3tpass', 's3cr3tpass'],
    ['MYSQL_PWD=correcthorse mysql', 'correcthorse'],
    ['STRIPE_KEY=a1b2c3d4e5f6', 'a1b2c3d4e5f6'],
    ['KEY=a1b2c3d4e5f6', 'a1b2c3d4e5f6'],
    ['export KEY=correcthorse', 'correcthorse'],
    ['rk_live_a1b2c3d4e5f6', 'a1b2c3d4e5f6'],
    ['rk_a1b2c3d4e5f6a7b8', 'a1b2c3d4e5f6a7b8'],
    ['ENCRYPTION_KEY=0f1e2d3c4b5a', '0f1e2d3c4b5a'],
    ["encryptionKey: '0f1e 2d3c'", '0f1e 2d3c'],
    ['signing_key = 0f1e2d3c4b5a', '0f1e2d3c4b5a'],
    ['pass: s3cr3tpass', 's3cr3tpass'],
    ['{"user": "ana", "pass": "correct horse"}', 'correct horse'],
    ['dbPass = "correct horse"', 'correct horse'],
    ['tool --user ana --pass s3cr3tpass', 's3cr3tpass'],
    ['client_credentials=shop:a1b2c3d4', 'a1b2c3d4'],
    ["clientCredentials: 'shop a1b2c3d4'", 'a1b2c3d4'],
    ['tool --api-key 9f8e7d6c5b', '9f8e7d6c5b'],
    ['Cookie: sid=1a2b3c4d5e', '1a2b3c4d5e'],
    ['OPENAI: sk-proj-abcdef0123456789', 'abcdef0123456789'],
    ['ghp_abcdefghijklmnop1234', 'abcdefghijklmnop1234'],
    ['AKIAABCDEFGHIJKLMNOP', 'ABCDEFGHIJKLMNOP'],
    ['postgres://shop:pa55@db.example.com/shop', 'pa55'],
    ['git clone https://a1b2c3d4@example.com/shop.git', 'a1b2c3d4'],
    ['origin https://correcthorse:@example.com/shop', 'correcthorse'],
    ['http://correcthorse:x-oauth-basic@example.com', 'correcthorse'],
    ['redis://a1b2c3d4e5f6a7b8c9d0e1f2@cache.example.com:6379', 'a1b2c3d4e5f6'],
    ['https://x.example.com/a?X-Amz-Signature=deadbeef01&b=1', 'deadbeef01'],
    ['https://hooks.slack.com/services/T0/B0/abcDEF', 'abcDEF'],
    ['eyJhbGciOi.eyJzdWIiOi.c2lnbmF0dXJl', 'c2lnbmF0dXJl'],
    ['curl -u ana:s3nh4 https://x', 's3nh4'],
    ['mysqldump -h db -ps3nh4 shop', 's3nh4'],
    ['-----BEGIN RSA PRIVATE KEY-----\nMIIEow\nabc\n', 'MIIEow'],
    [
      'a\n-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----\nb',
      'MIIE',
    ],
  ])('masks %j', (text, secret) => {
    const kept = masked(text)
    expect(kept).not.toContain(secret)
    expect(kept).toContain('[masked]')
    expect(masked(kept)).toBe(kept)
  })

  it.each([
    'the password field is empty',
    'a secret garden, a token of thanks',
    'fn token(password: String) -> Result<Token, Error>',
    'const token = await getToken(user)',
    'let api_key = config.api_key;',
    'password = process.env.DB_PASSWORD',
    'TOKEN=$TOKEN npm run x',
    'authorization: required',
    'tokens: 4096 of 8192',
    'a basic idea and a bearer of news',
    'grant_type=client_credentials&scope=a',
    'tests pass: 120 of 130, bypass: v2beta1',
    'all 130 tests pass 2026-12-25',
    'compass = a1b2c3d4',
    'PWD=/home/ana/web OLDPWD=/home/ana',
    'PRIMARY KEY (id), sort_key: created_at2',
    'the key: v2-of-the-plan',
    "key: 'src/index.ts'",
    'git@github.com:acme/shop.git',
    'ssh://git@github.com/acme/shop.git',
    'postgres://ana@localhost/shop',
    'https://example.com/@acme/shop?by=ana@example.com',
    'https://example.com/a and ana@example.com',
    'KEY: the one that opens it',
    "const KEY = 'src'",
    'docker run -p 80:80 -u 1000:1000 x',
    'https://example.com/a?b=1',
    'src/token.rs:12',
  ])('leaves %j', (text) => {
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
