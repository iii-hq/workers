// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { ModelDetails, ModelDetailsPopover } from './ModelDetailsPopover'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

describe('ModelDetails', () => {
  it('spells out an API key provider: how it is paid for, the key and where it lives', () => {
    const html = renderToStaticMarkup(
      <ModelDetails
        modelId="openai::gpt-5"
        modelLabel="GPT-5"
        providerId="openai"
        providerLabel="OpenAI"
        provider={{
          id: 'openai',
          display_name: 'OpenAI',
          supports_model_listing: true,
          credential_env_var: 'OPENAI_API_KEY',
          credential_source: 'secret',
          configured: true,
          available: true,
        }}
        account={{
          label: 'sk-…a1b2',
          title: 'API key sk-…a1b2',
          multiple: false,
        }}
      />,
    )
    expect(html).toContain('OpenAI')
    expect(html).toContain('Login method')
    expect(html).toContain('API key')
    expect(html).toContain('Billed per request to your API key')
    expect(html).toContain('sk-…a1b2')
    expect(html).toContain('Secrets store')
    expect(html).toContain('Connected')
    expect(html).toContain('Provider settings')
  })

  it('names the subscription account and says when the provider is not responding', () => {
    const html = renderToStaticMarkup(
      <ModelDetails
        modelId="openai-codex::gpt-5"
        modelLabel="GPT-5"
        providerId="openai-codex"
        providerLabel="Codex"
        account={{
          label: 'me@example.com',
          title: 'ChatGPT account me@example.com',
          multiple: false,
          detail: '0f2b4c6d-1111',
          email: 'me@example.com',
          method: 'ChatGPT Pro account',
        }}
        unavailable
      />,
    )
    expect(html).toContain('ChatGPT Pro account')
    expect(html).toContain('Uses your plan, no API key')
    // Covered until the pointer is on it; nothing real in the page before.
    expect(html).toContain('aria-label="Show email"')
    expect(html).not.toContain('me@example.com')
    // The email names the account; the raw id isn't repeated under it.
    expect(html).not.toContain('0f2b4c6d-1111')
    expect(html).toContain('Not responding')
    expect(html).toContain('The chat stays on this model')
  })

  it('offers another account only when the provider has several', () => {
    const props = {
      modelId: 'claude-code::opus',
      modelLabel: 'Opus 4.7',
      providerId: 'claude-code',
      providerLabel: 'Claude Code',
    }
    const one = renderToStaticMarkup(
      <ModelDetails
        {...props}
        account={{
          label: 'Work',
          title: 'Work',
          color: 'blue',
          multiple: false,
        }}
      />,
    )
    expect(one).not.toContain('Switch account')
    const two = renderToStaticMarkup(
      <ModelDetails
        {...props}
        account={{
          id: 'work',
          label: 'Work',
          title: 'Work',
          color: 'blue',
          multiple: true,
        }}
      />,
    )
    expect(two).toContain('Switch account')
    expect(two).toContain('data-account-color="blue"')
  })
})

describe('Claude Code sign-in', () => {
  it('shows the email, organization and plan like /status', () => {
    const html = renderToStaticMarkup(
      <ModelDetails
        modelId="claude-code::opus"
        modelLabel="Opus 4.7"
        providerId="claude-code"
        providerLabel="Claude Code"
        account={{
          label: 'me@example.com',
          title: 'Claude Code account me@example.com',
          multiple: false,
          email: 'me@example.com',
          organization: 'iii',
          method: 'Claude Team account',
        }}
      />,
    )
    expect(html).toContain('Claude Team account')
    expect(html).toContain('Organization')
    expect(html).toContain('aria-label="Show organization"')
    expect(html).toContain('aria-label="Show email"')
    expect(html).not.toContain('me@example.com')
    // No accounts worker: no Account row naming a tmux account.
    expect(html).not.toContain('>Account<')
  })
})

describe('ModelDetailsPopover', () => {
  it('opens the details from the icon button', async () => {
    const container = document.body.appendChild(document.createElement('div'))
    const root = createRoot(container)
    try {
      act(() =>
        root.render(
          <ModelDetailsPopover
            modelId="openai::gpt-5"
            modelLabel="GPT-5"
            providerId="openai"
            providerLabel="OpenAI"
            account={null}
          >
            <span>icon</span>
          </ModelDetailsPopover>,
        ),
      )
      expect(document.querySelector('[data-model-details]')).toBeNull()
      const trigger = container.querySelector<HTMLButtonElement>(
        '[data-model-details-trigger]',
      )
      expect(trigger?.getAttribute('aria-label')).toContain('API key')
      await act(async () => trigger?.click())
      expect(document.querySelector('[data-model-details]')).not.toBeNull()
    } finally {
      act(() => root.unmount())
      container.remove()
    }
  })
})
