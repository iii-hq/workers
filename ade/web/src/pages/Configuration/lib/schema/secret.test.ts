import { describe, expect, it } from 'vitest'
import type { JsonValue } from '../../tabs/WorkersTab/api'
import { describeSetting } from './secret'

const login = { type: 'string', writeOnly: true }
const schema = {
  type: 'object',
  properties: {
    limit: { type: 'integer' },
    login,
    pin: { type: 'string', format: 'password' },
    account: { $ref: '#/definitions/Account' },
    accounts: { type: 'array', items: { $ref: '#/definitions/Account' } },
    providers: {
      type: 'object',
      additionalProperties: { $ref: '#/definitions/Account' },
    },
    regions: {
      type: 'object',
      properties: { eu_name: { type: 'string' } },
      patternProperties: {
        '^eu_': login,
        '^us_': { $ref: '#/definitions/Account' },
      },
      additionalProperties: { type: 'string' },
    },
    source: {
      anyOf: [{ type: 'null' }, { $ref: '#/definitions/Source' }],
    },
  },
  definitions: {
    Account: {
      type: 'object',
      properties: {
        name: { type: 'string' },
        login,
        parent: { $ref: '#/definitions/Account' },
      },
    },
    Source: {
      oneOf: [
        { type: 'object', properties: { path: { type: 'string' } } },
        { type: 'object', properties: { login } },
      ],
    },
  },
}
const person = { name: 'Ada', login: 'x1' }

describe('describeSetting', () => {
  it('says what a plain setting is', () => {
    expect(describeSetting(5, ['limit'], schema)).toBe('5')
    expect(describeSetting('fast', ['mode'], null)).toBe('fast')
    expect(describeSetting(false, ['mode'], null)).toBe('Off')
    expect(describeSetting('', ['mode'], null)).toBe('Empty')
    expect(describeSetting(undefined, ['mode'], null)).toBe('Not set')
    expect(describeSetting(['a', 'b'], ['hosts'], null)).toBe('["a","b"]')
  })

  it.each([
    ['login', ['login'], 'x1'],
    ['pin', ['pin'], 'x1'],
    ['a field behind a reference', ['account', 'login'], 'x1'],
    ['a field of any key', ['providers', 'one', 'login'], 'x1'],
    ['a field whose name fits a pattern', ['regions', 'eu_1'], 'x1'],
    ['a named field that also fits one', ['regions', 'eu_name'], 'x1'],
    ['a field inside such a one', ['regions', 'us_1', 'login'], 'x1'],
    ['a field behind a union in a union', ['source', 'login'], 'x1'],
  ])('hides %s by its schema', (_, path, value) => {
    expect(describeSetting(value, path, schema)).toBe('Hidden')
  })

  it('hides only the secret inside a value', () => {
    const shown = '{"name":"Ada","login":"Hidden"}'
    expect(describeSetting(person, ['account'], schema)).toBe(shown)
    expect(describeSetting([person], ['accounts'], schema)).toBe(`[${shown}]`)
    expect(describeSetting({ one: person }, ['providers'], schema)).toBe(
      `{"one":${shown}}`,
    )
    const regions = { eu_1: 'x1', us_1: person, asia: 'x2' }
    expect(describeSetting(regions, ['regions'], schema)).toBe(
      `{"eu_1":"Hidden","us_1":${shown},"asia":"x2"}`,
    )
    expect(describeSetting({ login: 'x1' }, ['source'], schema)).toBe(
      '{"login":"Hidden"}',
    )
    expect(describeSetting({ old: { api_key: 'x1' } }, [], null)).toBe(
      '{"old":{"api_key":"Hidden"}}',
    )
  })

  it.each(['then', 'else'])(
    'hides what only its %s calls a secret',
    (branch) => {
      const conditional = {
        properties: { mode: { type: 'string' } },
        if: { properties: { mode: { const: 'password' } } },
        [branch]: { properties: { login } },
      }
      expect(describeSetting('x1', ['login'], conditional)).toBe('Hidden')
      expect(
        describeSetting({ mode: 'open', login: 'x1' }, [], conditional),
      ).toBe('{"mode":"open","login":"Hidden"}')
    },
  )

  it('hides a secret beside a reference, and one behind it', () => {
    const properties = { pin: { type: 'string', format: 'password' } }
    const account = { $ref: '#/definitions/Account' }
    const definitions = {
      ...schema.definitions,
      Wrapper: { allOf: [account], properties },
      Beside: { ...account, properties },
      Either: { anyOf: [{ ...account, properties }] },
    }
    for (const both of [
      { ...account, properties },
      { allOf: [account], properties },
      { else: { ...account, properties } },
      { $ref: '#/definitions/Wrapper' },
      { $ref: '#/definitions/Beside' },
      { anyOf: [account, { ...account, properties }] },
      { $ref: '#/definitions/Either/anyOf/0' },
    ]) {
      const root = { ...both, definitions }
      expect(describeSetting('x1', ['pin'], root)).toBe('Hidden')
      expect(describeSetting('x1', ['login'], root)).toBe('Hidden')
      expect(describeSetting('Ada', ['name'], root)).toBe('Ada')
    }
  })

  it.each(['prefixItems', 'additionalItems'])(
    'hides the secrets of %s',
    (key) => {
      const list = { [key]: key === 'prefixItems' ? [login] : login }
      expect(describeSetting(['x1'], [], list)).toBe('["Hidden"]')
    },
  )

  it('reads a schema that holds itself, however deep the value is', () => {
    const child = { allOf: [{ $ref: '#' }], description: 'the same again' }
    const root = {
      properties: { login, child },
      else: { properties: { child: { $ref: '#' } } },
    }
    const depth = 40
    let value: JsonValue = { login: 'x1' }
    for (let i = 0; i < depth; i += 1) value = { child: value }
    expect(describeSetting(value, [], root)).toContain('{"login":"Hidden"}')
    const path = [...Array(depth).fill('child'), 'login']
    expect(describeSetting('x1', path, root)).toBe('Hidden')
  })

  it('hides what a pattern it cannot read may be about', () => {
    const plain = { type: 'string' }
    const unreadable = '(?i)^eu'
    for (const odd of [
      { patternProperties: { [unreadable]: login } },
      {
        patternProperties: { [unreadable]: plain },
        additionalProperties: login,
      },
      { patternProperties: { '^eu\\-': login } },
    ]) {
      expect(describeSetting('x1', ['eu-1'], odd)).toBe('Hidden')
    }
    const readable = { patternProperties: { '^eu\\-': login } }
    expect(describeSetting('x1', ['us-1'], readable)).toBe('x1')
  })

  it('hides the argument after a flag that names a secret', () => {
    const args = ['--port', '3111', '--api-key', 'x1', '--quiet']
    expect(describeSetting(args, ['args'], null)).toBe(
      '["--port","3111","--api-key","Hidden","--quiet"]',
    )
    expect(describeSetting(['-token', 'x1'], ['args'], null)).toBe(
      '["-token","Hidden"]',
    )
    const off = ['--no-auth', '--port', '3111']
    expect(describeSetting(off, ['args'], null)).toBe(JSON.stringify(off))
  })

  it('goes by the name where the schema says nothing', () => {
    for (const name of [
      'api_key',
      'apiKey',
      'APIKey',
      'APIkey',
      'apikey',
      'token',
      'access_tokens',
      'clientSecret',
      'passwd',
      'dsn',
      'cookies',
      'auth',
    ]) {
      expect(describeSetting('x1', [name], null), name).toBe('Hidden')
    }
    for (const name of ['keyboard', 'max_tokens', 'maxTokens', 'author']) {
      expect(describeSetting('x1', [name], null), name).toBe('x1')
    }
  })

  it('hides an address or a text that carries a password', () => {
    for (const value of [
      'postgres://ada:x1@db/shop',
      'host=db password=x1',
      'redis://auth:x/1@cache',
      'redis://auth:12/x1@cache',
      'vault://token:x1',
      'https://example.com/?token=x1',
      'https://example.com/?page=2&access_token=x1',
      'https://example.com/?refresh_token=x1',
      'https://example.com/#id_token=x1',
      'https://example.com/?client_secret=x1',
      'https://example.com/?apiKey=x1',
      'https://example.com/?APIkey=x1',
      'https://example.com/?accesskey=x1',
      'https://example.com/?secretkey=x1',
      'PGPASSWORD=x1 psql',
      'password: x1',
      '{"password":"x1"}',
      'Bearer x1',
      'serve --api-key x1',
      'serve --verbose --api-key x1',
      'docker run --env PASSWORD=x1 shop',
      'helm install --set password=x1',
      'https://example.com/?accesstoken=x1',
      'https://example.com/?auth[token]=x1',
      'https://example.com/?api%5Fkey=x1',
      'https://example.com/?next=https%3A%2F%2Fa.example%2F%3Ftoken%3Dx1',
      'https://example.com/?X-Amz-Signature=x1',
      'Server=db; Password = x1',
    ]) {
      expect(describeSetting(value, ['url'], null)).toBe('Hidden')
      expect(describeSetting({ main: { url: value } }, ['db'], null)).toBe(
        '{"main":{"url":"Hidden"}}',
      )
    }
    for (const value of [
      'postgres://db/shop',
      'https://example.com/?page=2&max_tokens=5',
      'serve --port 3111 --max-tokens 5',
      '127.0.0.1:3111',
      'http://auth:3000',
      'https://auth.example.com:8443/realms',
    ]) {
      expect(describeSetting(value, ['url'], null)).toBe(value)
    }
  })
})
