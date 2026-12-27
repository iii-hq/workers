import { describe, expect, it } from 'vitest'
import { isSecretSetting } from './secret'

const schema = {
  type: 'object',
  properties: {
    limit: { type: 'integer' },
    login: { type: 'string', writeOnly: true },
    pin: { type: 'string', format: 'password' },
    account: { $ref: '#/definitions/Account' },
    providers: {
      type: 'object',
      additionalProperties: { $ref: '#/definitions/Account' },
    },
    source: {
      oneOf: [
        { type: 'object', properties: { path: { type: 'string' } } },
        { type: 'object', properties: { login: { writeOnly: true } } },
      ],
    },
  },
  definitions: {
    Account: {
      type: 'object',
      properties: {
        name: { type: 'string' },
        login: { type: 'string', writeOnly: true },
        parent: { $ref: '#/definitions/Account' },
      },
    },
  },
}

describe('isSecretSetting', () => {
  it.each([
    [['login']],
    [['pin']],
    [['account']],
    [['account', 'login']],
    [['providers', 'one', 'login']],
    [['providers', 'one']],
    [['source']],
    [['source', 'login']],
    [[]],
  ])('hides %j', (path) => {
    expect(isSecretSetting(schema, path)).toBe(true)
  })

  it.each([[['limit']], [['account', 'name']], [['source', 'path']]])(
    'shows %j',
    (path) => {
      expect(isSecretSetting(schema, path)).toBe(false)
    },
  )

  it('goes by the name where the schema says nothing', () => {
    for (const name of [
      'api_key',
      'apiKey',
      'token',
      'tokens',
      'clientSecret',
    ]) {
      expect(isSecretSetting(null, [name])).toBe(true)
    }
    for (const name of ['keyboard', 'max_tokens', 'maxTokens', 'mode']) {
      expect(isSecretSetting(null, [name])).toBe(false)
    }
  })
})
