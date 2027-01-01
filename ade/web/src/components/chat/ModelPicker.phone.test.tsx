// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ProviderListEntry } from '@/lib/models-catalog'
import type { ModelOption } from '@/types/chat'
import { ModelPicker } from './ModelPicker'

vi.mock('./ProviderConfigurationPanel', () => ({
  ProviderConfigurationPanel: () => <p>settings</p>,
}))

const PROVIDERS: ProviderListEntry[] = [
  {
    id: 'openai',
    display_name: 'OpenAI',
    supports_model_listing: true,
    credential_env_var: 'OPENAI_API_KEY',
    configured: true,
    available: true,
  },
]
const OPTIONS: ModelOption[] = [
  {
    id: 'openai::gpt-5',
    label: 'gpt-5',
    contextWindow: 400_000,
    price: { input: 2, output: 12 },
  },
  { id: 'openai::gpt-4.1', label: 'gpt-4.1' },
]

let root: Root

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // A phone: every layout query matches.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: true,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  Element.prototype.scrollIntoView = () => {}
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ModelPicker
          value="openai::gpt-5"
          options={OPTIONS}
          providers={PROVIDERS}
          thinkingLevel="default"
          onChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          showProviderConfiguration
        />
      </TooltipProvider>,
    ),
  )
  await act(async () =>
    document.querySelector<HTMLElement>('[data-model-trigger]')?.click(),
  )
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const sheets = () => document.querySelectorAll('[role="dialog"]')
const button = (label: string) => {
  const found = [
    ...document.querySelectorAll<HTMLButtonElement>('button'),
  ].find(
    (el) =>
      !el.closest('[inert]') &&
      (el.getAttribute('aria-label') === label ||
        el.textContent?.trim() === label),
  )
  if (!found) throw new Error(`no button ${label}`)
  return found
}

describe('the model menu on a phone', () => {
  it('lists each model with its size and price', () => {
    expect(sheets()).toHaveLength(1)
    expect(sheets()[0]?.textContent).toContain('400k · $2 / $12')
  })

  it('opens details and a provider as pages of the one sheet, each with a way back', async () => {
    await act(async () => button('Details of GPT-5').click())
    expect(sheets()).toHaveLength(1)
    await act(async () => button('back to models').click())
    await act(async () => button('Configure').click())
    expect(sheets()).toHaveLength(1)
    expect(sheets()[0]?.textContent).toContain(
      'Credentials and provider-specific settings.',
    )
    await act(async () => button('back to models').click())
    expect(
      document.querySelector('input[aria-label="filter models"]'),
    ).not.toBeNull()
  })
})
