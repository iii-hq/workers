import { describe, expect, it } from 'vitest'
import {
  buildProviderAccounts,
  parseAntigravityStatus,
  parseCopilotStatus,
} from './provider-accounts'
import { connectionKindOf } from './provider-connection'

describe('connectionKindOf', () => {
  it('tells API keys from subscriptions and local models', () => {
    expect(connectionKindOf('openai')).toBe('api')
    expect(connectionKindOf('anthropic')).toBe('api')
    expect(connectionKindOf('openai-codex')).toBe('subscription')
    expect(connectionKindOf('claude-code')).toBe('subscription')
    expect(connectionKindOf('github-copilot')).toBe('subscription')
    expect(connectionKindOf('llamacpp')).toBe('local')
  })

  it('reads a provider that owns its sign-in as a subscription', () => {
    expect(connectionKindOf('new-plan', {})).toBe('subscription')
    expect(
      connectionKindOf('new-api', {
        credential_env_var: 'NEW_API_KEY',
      }),
    ).toBe('api')
  })
})

describe('buildProviderAccounts', () => {
  it('names the Claude Code account, marking several as multiple', () => {
    const one = buildProviderAccounts({
      claude: {
        account: { id: 'work', name: 'Work', color: 'blue', email: 'w@x.dev' },
        count: 1,
      },
      codex: null,
      keyHints: new Map(),
    })
    expect(one.get('claude-code')).toMatchObject({
      label: 'Work',
      color: 'blue',
      multiple: false,
    })
    const two = buildProviderAccounts({
      claude: {
        account: { id: 'home', name: 'Home', color: 'green', email: null },
        count: 2,
      },
      codex: null,
      keyHints: new Map(),
    })
    expect(two.get('claude-code')).toMatchObject({
      label: 'Home',
      multiple: true,
    })
  })

  it('names the Codex sign-in by a short id and API keys by their hint', () => {
    const accounts = buildProviderAccounts({
      claude: { account: null, count: 0 },
      codex: {
        accountId: '0f2b4c6d-1111-2222-3333-444455556666',
        email: 'me@example.com',
        plan: 'pro',
      },
      keyHints: new Map([['openai', 'sk-…a1b2']]),
    })
    expect(accounts.get('openai-codex')).toMatchObject({
      label: 'me@example.com',
      email: 'me@example.com',
      method: 'ChatGPT Pro account',
    })
    expect(accounts.get('openai')).toMatchObject({
      label: 'sk-…a1b2',
      title: 'API key sk-…a1b2',
    })
    expect(accounts.has('claude-code')).toBe(false)
  })

  it('falls back to Claude Code’s own sign-in when no accounts worker names one', () => {
    const accounts = buildProviderAccounts({
      claude: { account: null, count: 0 },
      codex: null,
      keyHints: new Map(),
      claudeSignIn: {
        email: 'me@example.com',
        organization: 'iii',
        plan: 'team',
      },
    })
    expect(accounts.get('claude-code')).toMatchObject({
      label: 'me@example.com',
      email: 'me@example.com',
      organization: 'iii',
      method: 'Claude Team account',
      multiple: false,
    })
  })
})

describe('Copilot and Antigravity sign-ins', () => {
  it('names the GitHub user and the Copilot plan', () => {
    const copilot = parseCopilotStatus({
      signed_in: true,
      login: 'octo',
      email: 'octo@example.com',
      plan: 'individual',
    })
    const account = buildProviderAccounts({
      claude: { account: null, count: 0 },
      codex: null,
      keyHints: new Map(),
      copilot,
    }).get('github-copilot')
    expect(account?.username).toBe('octo')
    expect(account?.email).toBe('octo@example.com')
    expect(account?.method).toBe('Copilot Individual account')
    expect(parseCopilotStatus({ signed_in: false })).toBeNull()
  })

  it('reads how agy signed in', () => {
    const agy = parseAntigravityStatus({
      signed_in: true,
      credentials: { token_file: true, api_key: false, adc: false },
    })
    expect(agy?.method).toBe('google')
    const account = buildProviderAccounts({
      claude: { account: null, count: 0 },
      codex: null,
      keyHints: new Map(),
      antigravity: agy,
    }).get('antigravity')
    expect(account?.method).toBe('Google account')
    expect(
      parseAntigravityStatus({
        signed_in: null,
        credentials: { api_key: true },
      })?.method,
    ).toBe('gemini-key')
    expect(parseAntigravityStatus({ signed_in: false })).toBeNull()
    // Unknown sign-in (agy could not be probed) with no key or ADC: none.
    expect(
      parseAntigravityStatus({ signed_in: null, credentials: {} }),
    ).toBeNull()
    const keyed = buildProviderAccounts({
      claude: { account: null, count: 0 },
      codex: null,
      keyHints: new Map(),
      antigravity: { method: 'gemini-key' },
    }).get('antigravity')
    expect(connectionKindOf('antigravity', null, keyed)).toBe('api')
  })
})
