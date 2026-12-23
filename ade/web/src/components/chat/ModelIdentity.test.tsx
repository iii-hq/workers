import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type { ProviderAccount } from '@/lib/provider-accounts'
import { ModelIdentityMeta, modelIdentityTitle } from './ModelIdentity'
import { flattenSearchGroups } from './model-picker-catalog'
import {
  getModelPresentation,
  modelNameFromId,
} from './model-picker-presentation'
import { replyModelName } from './reply-harness'

const WORK: ProviderAccount = {
  label: 'Work',
  title: 'Claude Code account Work',
  color: 'blue',
  multiple: true,
}

describe('ModelIdentityMeta', () => {
  it('names the provider and marks an API key apart from a subscription', () => {
    const api = renderToStaticMarkup(
      <ModelIdentityMeta providerId="openai" providerLabel="OpenAI" />,
    )
    expect(api).toContain('OpenAI')
    expect(api).toContain('data-connection-kind="api"')
    expect(api).toContain('API key')
    const plan = renderToStaticMarkup(
      <ModelIdentityMeta providerId="openai-codex" providerLabel="Codex" />,
    )
    expect(plan).toContain('data-connection-kind="subscription"')
    expect(plan).toContain('Subscription')
  })

  it('names the account only when the provider has several', () => {
    const several = renderToStaticMarkup(
      <ModelIdentityMeta
        providerId="claude-code"
        providerLabel="Claude Code"
        account={WORK}
      />,
    )
    expect(several).toContain('data-model-account')
    expect(several).toContain('Work')
    expect(several).toContain('data-account-color="blue"')
    const single = renderToStaticMarkup(
      <ModelIdentityMeta
        providerId="claude-code"
        providerLabel="Claude Code"
        account={{ ...WORK, multiple: false }}
      />,
    )
    expect(single).not.toContain('data-model-account')
  })

  it('spells the whole identity for a tooltip', () => {
    expect(
      modelIdentityTitle({
        modelLabel: 'GPT-5',
        providerLabel: 'Codex',
        kind: 'subscription',
        account: null,
      }),
    ).toBe('GPT-5 · Codex · Subscription')
  })
})

describe('flattenSearchGroups', () => {
  it('lists models without headings and one Configure row per unset provider', () => {
    const rows = flattenSearchGroups(
      [
        {
          label: 'anthropic',
          options: [{ id: 'anthropic::opus', label: 'opus' }],
        },
        {
          label: 'openai',
          options: [{ id: 'openai::gpt-5', label: 'gpt-5' }],
        },
      ],
      [
        {
          id: 'anthropic',
          display_name: 'Anthropic',
          supports_model_listing: true,
          credential_env_var: 'ANTHROPIC_API_KEY',
          configured: true,
          available: true,
        },
        {
          id: 'openai',
          display_name: 'OpenAI',
          supports_model_listing: true,
          credential_env_var: 'OPENAI_API_KEY',
          configured: false,
          available: true,
        },
      ],
    )
    expect(rows).toEqual([
      { kind: 'model', option: { id: 'anthropic::opus', label: 'opus' } },
      { kind: 'configure', providerId: 'openai' },
    ])
  })
})

describe('model names read off an id', () => {
  it('names a model the catalog does not list right now', () => {
    expect(modelNameFromId('openai-codex::gpt-5.5')).toBe('GPT-5.5')
    expect(getModelPresentation('openai-codex::gpt-5', [], [])).toEqual({
      label: 'GPT-5',
      provider: 'Codex',
      unavailable: true,
    })
  })

  it('takes the model half of a reply id', () => {
    expect(replyModelName('openrouter/aion-labs/aion-3.5', 'openrouter')).toBe(
      'aion-3.5',
    )
    expect(replyModelName('claude-sonnet-5-5', 'claude-code')).toBe(
      'claude-sonnet-5-5',
    )
    expect(replyModelName('openai-codex::gpt-5', 'openai-codex')).toBe('gpt-5')
  })
})
