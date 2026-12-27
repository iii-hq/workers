import { describe, expect, it } from 'vitest'
import { sensitiveFinder } from './sensitive'

const found = (text: string, words: string[] = []) =>
  sensitiveFinder(words)(text).map(([start, end]) => text.slice(start, end))

describe('what broadcast mode hides', () => {
  it.each([
    ['Write to ana.lopez+x@mail.example.com.', 'ana.lopez+x@mail.example.com'],
    ['ana.lópez@example.com', 'ana.lópez@example.com'],
    ['ana@bücher.de', 'ana@bücher.de'],
    ['ana@bu\u0308cher.de', 'ana@bu\u0308cher.de'],
    ['jose\u0301@example.com', 'jose\u0301@example.com'],
    ['ana@example.भारत', 'ana@example.भारत'],
    ['ssh 192.0.2.17 now', '192.0.2.17'],
    ['ws://100.64.0.7:49134', '100.64.0.7'],
    ['at fd7a:115c:a1e0::17 today', 'fd7a:115c:a1e0::17'],
    ['peer:fd7a:115c::17', 'fd7a:115c::17'],
    ['::ffff:192.168.1.5', '::ffff:192.168.1.5'],
    ['[2001:db8::8a2e:370:7334]:443', '2001:db8::8a2e:370:7334'],
    ['2001:db8:85a3:0:0:8a2e:370:7334', '2001:db8:85a3:0:0:8a2e:370:7334'],
    ['key sk-ant-api03-AAAABBBB', 'sk-ant-api03-AAAABBBB'],
    ['ghp_abcdefgh12345678', 'ghp_abcdefgh12345678'],
    ['tskey-auth-kAbCdEf-GhIjKl', 'tskey-auth-kAbCdEf-GhIjKl'],
    ['eyJhbGciOiJI.eyJzdWIi.c2ln', 'eyJhbGciOiJI.eyJzdWIi.c2ln'],
    ['OPENAI_API_KEY="abc def!"', 'OPENAI_API_KEY="abc def!'],
    ['AWS_SECRET_ACCESS_KEY=wJalr/XUt+n', 'AWS_SECRET_ACCESS_KEY=wJalr/XUt+n'],
    ['SECRET_KEY=abcdef', 'SECRET_KEY=abcdef'],
    ['password: "p@ss w0rd!"', 'password: "p@ss w0rd!'],
    [
      String.raw`{\"password\":\"hunter22\"}`,
      String.raw`password\":\"hunter22`,
    ],
    [
      'postgres://admin:s3cretpw@localhost:5432/db',
      'postgres://admin:s3cretpw@',
    ],
    [
      'postgres://admin:p@ssw0rd@localhost:5432/db',
      'postgres://admin:p@ssw0rd@',
    ],
    [String.raw`{"password":"ab\"cdefgh"}`, String.raw`password":"ab\"cdefgh`],
    ['?email=ana%40example.com&x=1', 'ana%40example.com'],
    ['PRIVATE_KEY=0xabc123def', 'PRIVATE_KEY=0xabc123def'],
    [
      '-----BEGIN PRIVATE KEY-----\nMIIEvQ\nx8Zq==\n-----END PRIVATE KEY-----',
      'MIIEvQ\nx8Zq==',
    ],
    [`  ${'aB3/'.repeat(16)}`, 'aB3/'.repeat(16)],
    ['sk_live_abcdefgh1234', 'sk_live_abcdefgh1234'],
    ['Authorization: Bearer abcdef123', 'Bearer abcdef123'],
    ['It cost $1,204.50 today', '$1,204.50'],
    ['raised $5M in May', '$5M'],
    ['CHF 500 a day', 'CHF 500'],
    ["1'500 EUR", "1'500 EUR"],
    ['¥5000', '¥5000'],
    ['99 USD', '99 USD'],
    ['call +1 (555) 123-4567 now', '+1 (555) 123-4567'],
    ['+15551234567', '+15551234567'],
    ['₹500', '₹500'],
    ['$5 a month', '$5'],
    ['Authorization: Basic YW5hOnNlY3JldA==', 'Basic YW5hOnNlY3JldA=='],
    ['DB_PASSWORD=Xk9$mQ2)rT7&vL', 'DB_PASSWORD=Xk9$mQ2)rT7&vL'],
    ['password=ab,cdefgh123', 'password=ab,cdefgh123'],
    ['password: p@ss,w0rd!', 'password: p@ss,w0rd!'],
    ['DB_PASSWORD = Xk9$m(Q2rT7vL', 'DB_PASSWORD = Xk9$m(Q2rT7vL'],
    ['password: Xk9$mQ2)rT7&vL', 'password: Xk9$mQ2)rT7&vL'],
    ['password: p@ss,w0rd!  # prod', 'password: p@ss,w0rd!'],
    ['DB_PASSWORD=7KVkRtff(+|uA[Nfyoto', 'DB_PASSWORD=7KVkRtff(+|uA[Nfyoto'],
    ['password:       hunter22', 'hunter22'],
    ['STRIPE_KEY=abcdef1234567890', 'STRIPE_KEY=abcdef1234567890'],
    [`TOKEN="${'a1'.repeat(600)}"`, 'a1'.repeat(600)],
    ['AKIAIOSFODNN7EXAMPLE', 'AKIAIOSFODNN7EXAMPLE'],
  ])('%s', (text, hidden) => {
    expect(found(text).join('|')).toContain(hidden)
    // As a code editor draws it.
    const drawn = (value: string) => value.replaceAll(' ', '\u00a0')
    expect(found(drawn(text)).join('|')).toContain(drawn(hidden))
  })

  it.each([
    // Function ids are on every page of iii, and full of hex letters.
    'state::get database::add cafe::fade a::b router::models::list',
    'harness::ask::list ade::face std::vec::Vec',
    'iii-cloud::secret::provide creds::credential::lookup auth::token::refresh',
    // This machine is nobody's address.
    'Local engine 127.0.0.1:49134, 0.0.0.0:3113 and [::1]:3113',
    'Done at 12:30:05 on 2026-12-24, version 1.18.1',
    '+2026-12-24 10:00:00 +0100, +12 -3 lines, x+15551234567',
    'tokens: 42, max_tokens = 32000, 1204567 tokens',
    'if ($1 == $HOME) echo "$#"',
    'password: string, token: undefined',
    'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855',
    'sk-button-primary npm_config_registry react@19.2.6 vite@6.0.0-beta.next',
    'asia-southeast1 hf_hub_download tokenizer: cl100k_base token_usage: 12345678',
    '<Field token={token} secret={value} />',
    'export TOKEN=$TOKEN SECRET=${SECRET}',
    'if (password === confirm) return',
    'const token = getToken() ?? readToken(host, id)',
    'let token = CancellationToken::new();',
    'const token = createToken({ id })',
    'const token = jwt.sign({ id }, key)',
    'const token = getToken(user?.id) || getToken(items[0]) || getToken(!force)',
    'https://example.com:3113/path?tab=2',
  ])('not in: %s', (text) => {
    expect(found(text)).toEqual([])
  })

  it('takes the person’s own words literally, in any case', () => {
    expect(found('For ACME Ltd. and acme  ltd.', ['Acme Ltd.'])).toEqual([
      'ACME Ltd.',
      'acme  ltd.',
    ])
    expect(found('a.b axb', ['a.b'])).toEqual(['a.b'])
    expect(found('Bobby and Bob', ['Bob', 'Bobby'])).toEqual(['Bobby', 'Bob'])
    expect(found('New York City', ['New York', 'York City'])).toEqual([
      'New York City',
    ])
    expect(found('Zoe\u0308 and Zo\u00eb', ['Zo\u00eb'])).toHaveLength(2)
    expect(found('9/11 [x] a-b', ['9/11', '[x]', 'a-b'])).toHaveLength(3)
  })

  it('ends a secret where its string ends', () => {
    expect(found(String.raw`{\"password\":\"hunter22\",\"port\":80}`)).toEqual([
      String.raw`password\":\"hunter22`,
    ])
    expect(found('{"password":"hunter22","port":80}')).toEqual([
      'password":"hunter22',
    ])
  })

  it('never uncovers the rest of a detail with a word in it', () => {
    expect(found('ana@example.com', ['ana'])).toEqual(['ana@example.com'])
    expect(found('ACME_API_KEY=abcdef123456', ['Acme'])).toEqual([
      'ACME_API_KEY=abcdef123456',
    ])
    expect(found('sk-ant-api03-ACME1234', ['ACME'])).toEqual([
      'sk-ant-api03-ACME1234',
    ])
  })

  // It runs on every change of a line, on the page's one thread.
  it('stays fast on text made to slow it down', () => {
    const find = sensitiveFinder(['Acme'])
    for (const piece of [
      'eyJaaaaaaaa-',
      'a',
      'a.',
      '1.',
      '1:',
      ':',
      'token_',
      'password="',
      '\\"',
      'a@',
      'a://b:',
      '$1,',
      '1\u00a0',
      'sk-',
      'bearer ',
      '-----BEGIN PRIVATE KEY-----',
      'aB3/',
      '\n ',
      'a%40',
      '+1 ',
      'x_key=',
      'password=a',
      'password: ',
      'token:true:',
      'pwd:null:',
      'password:                    ',
      '\u00a0',
    ]) {
      const text = piece.repeat(Math.ceil(60_000 / piece.length))
      const start = performance.now()
      find(text)
      expect(performance.now() - start, piece).toBeLessThan(1_500)
    }
  })
})
