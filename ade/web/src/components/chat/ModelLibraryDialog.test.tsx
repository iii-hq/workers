// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { onModelLibraryRequest } from '@/lib/model-library/open'
import { ModelLibraryDialog } from './ModelLibraryDialog'

const readSetting = vi.hoisted(() => vi.fn(async () => 'automatic'))
vi.mock('@/lib/registry-search', () => ({
  readRegistrySearch: readSetting,
}))
vi.mock('@/lib/workers-registry', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/workers-registry')>()),
  fetchRegistryProviders: async () => [
    {
      name: 'provider-deepseek',
      description: 'DeepSeek provider worker',
      version: '0.2.1',
      tags: ['provider'],
    },
    {
      name: 'provider-anthropic',
      description: 'Anthropic provider worker',
      version: '1.0.0',
      tags: ['provider'],
    },
  ],
}))

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const options = [
  { id: 'anthropic::claude-opus-5', label: 'claude-opus-5' },
  { id: 'anthropic::claude-haiku-5', label: 'claude-haiku-5' },
  { id: 'github-copilot::gpt-4.1', label: 'gpt-4.1' },
]
const providers = [
  {
    id: 'anthropic',
    display_name: 'Anthropic',
    configured: true,
    available: true,
  },
  {
    id: 'github-copilot',
    display_name: 'GitHub Copilot',
    configured: true,
    available: true,
  },
  { id: 'openai', display_name: 'OpenAI', configured: false, available: true },
] as never

function render() {
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  act(() =>
    root.render(
      <TooltipProvider>
        <ModelLibraryDialog
          open
          onOpenChange={() => {}}
          options={options}
          providers={providers}
        />
      </TooltipProvider>,
    ),
  )
  return {
    cleanup: () => {
      act(() => root.unmount())
      container.remove()
    },
  }
}

const groups = () =>
  [...document.body.querySelectorAll<HTMLElement>('[data-provider-group]')].map(
    (group) => group.dataset.providerGroup,
  )

function search(text: string) {
  const input = document.body.querySelector<HTMLInputElement>(
    'input[aria-label="search providers"]',
  )
  if (!input) throw new Error('search missing')
  act(() => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

describe('ModelLibraryDialog', () => {
  it('lists each provider with its state, and no model to pick', async () => {
    const view = render()
    try {
      const states = () =>
        [...document.querySelectorAll('[data-provider-group] button')].map(
          (button) => button.getAttribute('aria-label'),
        )
      expect(states()).toEqual([
        'Configure Anthropic: 2 models',
        'Configure GitHub Copilot: 1 model',
        'Configure OpenAI: Not set up',
      ])
      expect(document.querySelector('[data-model-option]')).toBeNull()
      search('copilot')
      expect(groups()).toEqual(['github-copilot'])
      search('nothing-like-this')
      await act(async () => {})
      expect(groups()).toEqual([])
      expect(document.body.textContent).toContain('No provider matches')
    } finally {
      view.cleanup()
    }
  })

  it('keeps a deliberate lookup when the query is cleared and retyped', async () => {
    readSetting.mockResolvedValue('disabled')
    const view = render()
    try {
      search('deep')
      await act(async () => {})
      const once = [...document.querySelectorAll('button')].find(
        (button) => button.textContent === 'Search registry once',
      )
      await act(async () => once?.click())
      search('')
      search('deepseek')
      await act(async () => {})
      expect(
        document.querySelector('[data-registry-provider="provider-deepseek"]'),
      ).not.toBeNull()
    } finally {
      view.cleanup()
      readSetting.mockResolvedValue('automatic')
    }
  })

  it('search finds providers to add, each with Add provider', async () => {
    const view = render()
    try {
      search('deep')
      await act(async () => {})
      const section = document.body.querySelector(
        '[data-registry-provider="provider-deepseek"]',
      )
      expect(section?.textContent).toContain('DeepSeek')
      // The accessible name contains the visible label (WCAG 2.5.3).
      expect(
        section?.querySelector('button[aria-label="Add provider DeepSeek"]')
          ?.textContent,
      ).toBe('Add provider')
      // An installed provider is not offered again.
      search('anthropic')
      await act(async () => {})
      expect(document.body.querySelector('[data-registry-provider]')).toBeNull()
      expect(document.body.textContent).not.toContain('No provider matches')
    } finally {
      view.cleanup()
    }
  })

  it('offers Add provider beside the search', () => {
    const view = render()
    try {
      const add = document.body.querySelector<HTMLButtonElement>(
        'button[aria-label="Add a provider"]',
      )
      if (!add) throw new Error('add provider missing')
      const asked = vi.fn()
      const off = onModelLibraryRequest(asked)
      act(() => add.click())
      off()
      expect(asked).toHaveBeenCalledWith({ view: 'add-provider' })
    } finally {
      view.cleanup()
    }
  })
})
