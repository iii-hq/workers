import { describe, expect, it } from 'vitest'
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
    expect(describeSetting({ login: 'x1' }, ['source'], schema)).toBe(
      '{"login":"Hidden"}',
    )
    expect(describeSetting({ old: { api_key: 'x1' } }, [], null)).toBe(
      '{"old":{"api_key":"Hidden"}}',
    )
  })

  it('goes by the name where the schema says nothing', () => {
    for (const name of [
      'api_key',
      'apiKey',
      'APIKey',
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
      'https://example.com/?token=x1',
    ]) {
      expect(describeSetting(value, ['url'], null)).toBe('Hidden')
      expect(describeSetting({ main: { url: value } }, ['db'], null)).toBe(
        '{"main":{"url":"Hidden"}}',
      )
    }
    expect(describeSetting('postgres://db/shop', ['url'], null)).toBe(
      'postgres://db/shop',
    )
  })
})
