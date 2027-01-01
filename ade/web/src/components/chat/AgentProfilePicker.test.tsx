// @vitest-environment jsdom
import { act, useEffect } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { requestPanelOpen } from '@/lib/panel-context'
import {
  AgentProfilePicker,
  type AgentProfilePickerProps,
  orderAgents,
} from './AgentProfilePicker'
import { DEFAULT_SYSTEM_PROMPT_STATE } from './system-prompt-selection'

vi.mock('@/lib/panel-context', () => ({ requestPanelOpen: vi.fn() }))
vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
const entry = {
  id: 'default',
  name: 'Default',
  description: 'General tasks',
  logo: null,
  icon: null,
  model: null,
  skill_count: null,
  modified_at: '',
}
const reviewer = {
  ...entry,
  id: 'reviewer',
  name: 'Reviewer',
  model: 'test-model',
  reasoning_effort: 'high',
  composer_placeholder: 'Review this change.',
}
let root: Root | undefined
afterEach(async () => {
  await act(async () => root?.unmount())
  document.body.replaceChildren()
  vi.clearAllMocks()
})

async function mount(props: Partial<AgentProfilePickerProps> = {}) {
  const onAgentProfileChange = vi.fn()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root?.render(
      <AgentProfilePicker
        systemPrompt={DEFAULT_SYSTEM_PROMPT_STATE}
        onSystemPromptChange={vi.fn()}
        onAgentProfileChange={onAgentProfileChange}
        agentEntries={[
          entry,
          reviewer,
          { ...entry, id: 'hidden', hidden: true },
        ]}
        {...props}
      />,
    ),
  )
  return onAgentProfileChange
}

async function open() {
  const trigger = document.querySelector<HTMLButtonElement>(
    '[aria-label^="Agent profile:"]',
  )
  await act(async () => trigger?.click())
}

describe('agent profile picker', () => {
  it('finds an agent by its name or its description, and says when none fits', async () => {
    await mount()
    await open()
    const search = document.querySelector<HTMLInputElement>(
      '[aria-label="Search agents"]',
    )
    const find = (query: string) =>
      act(async () => {
        Object.getOwnPropertyDescriptor(
          HTMLInputElement.prototype,
          'value',
        )?.set?.call(search, query)
        search?.dispatchEvent(new Event('input', { bubbles: true }))
      })
    const names = () =>
      [...document.querySelectorAll('[aria-label$=" agent profile"]')].map(
        (choice) => choice.getAttribute('aria-label'),
      )
    await find('review')
    expect(names()).toEqual(['Use Reviewer agent profile'])
    await find('zebra')
    expect(names()).toEqual([])
    expect(document.body.textContent).toContain('No agent matches “zebra”.')
  })

  it('preserves a selected profile even when it is missing from the catalog', async () => {
    const change = await mount({
      agentProfile: { id: 'archived', name: 'My saved agent' },
      preselectDefaultAgent: true,
    })
    expect(
      document.querySelector('[aria-label="Agent profile: My saved agent"]'),
    ).not.toBeNull()
    expect(change).not.toHaveBeenCalled()
  })

  it.each([
    { systemPrompt: DEFAULT_SYSTEM_PROMPT_STATE },
    {
      systemPrompt: {
        ...DEFAULT_SYSTEM_PROMPT_STATE,
        choice: { named: 'custom-reviewer' },
      },
      preselectDefaultAgent: true,
    },
    {
      systemPrompt: DEFAULT_SYSTEM_PROMPT_STATE,
      preselectDefaultAgent: true,
      selectionLocked: true,
    },
  ])(
    'does not replace a non-draft, manual, or locked configuration',
    async (props) => {
      const change = await mount(props)
      expect(change).not.toHaveBeenCalled()
    },
  )

  it('selects the complete profile snapshot and excludes hidden profiles', async () => {
    const change = await mount()
    await open()
    expect(
      document.querySelector('[aria-label="Use hidden agent profile"]'),
    ).toBeNull()
    const choice = document.querySelector<HTMLButtonElement>(
      '[aria-label="Use Reviewer agent profile"]',
    )
    expect(choice).not.toBeNull()
    await act(async () => choice?.click())
    expect(change).toHaveBeenCalledWith(
      {
        id: 'reviewer',
        name: 'Reviewer',
        model: 'test-model',
        reasoningEffort: 'high',
        composerPlaceholder: 'Review this change.',
      },
      undefined,
    )
  })

  it('keeps the manual editor reachable with an empty catalog', async () => {
    await mount({ agentEntries: [] })
    await open()
    const button = (label: string) =>
      Array.from(document.querySelectorAll('button')).find(
        (candidate) => candidate.textContent?.trim() === label,
      )
    expect(button('New agent')).toBeDefined()
    await act(async () => button('New agent')?.click())
    expect(requestPanelOpen).toHaveBeenCalledWith({
      pageId: 'directory',
      context: { collection: 'agents', action: 'create' },
    })

    await open()
    await act(async () => button('Manage agents')?.click())
    expect(requestPanelOpen).toHaveBeenLastCalledWith({
      pageId: 'directory',
      context: { collection: 'agents' },
    })
  })

  it('keeps worker controls mounted across profile-menu dismissals', async () => {
    const unmount = vi.fn()
    function WorkerControl() {
      useEffect(() => unmount, [])
      return <button type="button">Worker settings</button>
    }
    await mount({ details: <WorkerControl /> })
    await open()
    const choice = document.querySelector<HTMLButtonElement>(
      '[aria-label="Use Reviewer agent profile"]',
    )
    await act(async () => choice?.click())
    expect(unmount).not.toHaveBeenCalled()
    await open()
    expect(unmount).not.toHaveBeenCalled()
  })
})

describe('agent order', () => {
  const entry = (id: string, name: string) => ({
    id,
    name,
    description: '',
    logo: null,
    icon: null,
    model: null,
    skill_count: null,
    modified_at: '2026-12-04T00:00:00Z',
  })
  it('puts Default first, then every other profile by name', () => {
    const ordered = orderAgents([
      entry('workflow', 'Workflow'),
      entry('deepwork', 'Deepwork'),
      entry('default', 'Default'),
      entry('code-review', 'Code review'),
    ])
    expect(ordered.map((agent) => agent.id)).toEqual([
      'default',
      'code-review',
      'deepwork',
      'workflow',
    ])
  })
})
