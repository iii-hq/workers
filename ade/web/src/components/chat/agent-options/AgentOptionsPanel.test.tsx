// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { AgentOptionsView } from '@/lib/backend/acp-options'
import { ChatSettingsSheet } from '../ChatSettingsSheet'
import type { AgentOptionsHandle } from './use-agent-options'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

const opencode: AgentOptionsView = {
  rev: 2,
  options: [
    {
      id: 'mode',
      name: 'Mode',
      description: null,
      type: 'select',
      permission: true,
      value: 'plan',
      values: [
        { value: 'build', name: 'Build', description: 'Edits files.' },
        { value: 'plan', name: 'Plan', description: 'Only plans.' },
      ],
    },
    {
      id: 'fast-mode',
      name: 'Fast mode',
      description: null,
      type: 'boolean',
      permission: false,
      value: true,
      values: [],
    },
  ],
  chosen: true,
  asks: true,
  autoAllow: 'chat',
  modeFollows: true,
  rulesFollow: false,
}

function handle(view: AgentOptionsView = opencode): AgentOptionsHandle {
  return {
    view,
    error: null,
    refresh: vi.fn(),
    pick: vi.fn(),
    reset: vi.fn(),
  }
}

let root: Root | null = null
afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.replaceChildren()
})

function draw(
  agentOptions: AgentOptionsHandle | null,
  extra: { running?: boolean; agentOptionsDisabled?: boolean } = {},
) {
  act(() =>
    root?.render(
      <ChatSettingsSheet
        open
        onOpenChange={vi.fn()}
        model={null}
        modelOptions={[]}
        permissionMode="manual"
        showPermissionMode={false}
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        agentOptions={agentOptions}
        {...extra}
      />,
    ),
  )
}

function sheet(...args: Parameters<typeof draw>) {
  root = createRoot(document.body.appendChild(document.createElement('div')))
  draw(...args)
}

const modeRow = () =>
  [
    ...document.querySelectorAll<HTMLButtonElement>(
      '[aria-labelledby="chat-settings-behavior"] button',
    ),
  ].find((button) => button.textContent?.startsWith('Mode'))

describe('the agent options on a phone', () => {
  it('has no Mode row without options', () => {
    sheet(null)
    expect(modeRow()).toBeUndefined()
  })

  it('keeps the way back when the options go away on the page', () => {
    sheet(handle())
    act(() => modeRow()?.click())
    draw(null)
    const page = document.querySelector<HTMLElement>('[role="dialog"]')
    expect(page?.textContent).toContain('This agent has no options now.')
    const back = page?.querySelector<HTMLElement>(
      '[aria-label="Back to chat settings"]',
    )
    act(() => back?.click())
    expect(page?.textContent).toContain('Chat settings')
  })

  it('is a Mode row in Behavior that opens a page with the same content', () => {
    const options = handle()
    sheet(options, { running: true })
    const row = modeRow()
    expect(row?.textContent).toBe('ModePlan · Shows requests')
    act(() => row?.click())
    expect(options.refresh).toHaveBeenCalledTimes(1)
    const page = document.querySelector<HTMLElement>('[role="dialog"]')
    const legends = [...(page?.querySelectorAll('fieldset legend') ?? [])]
    expect(legends.map((legend) => legend.textContent)).toEqual(['Mode'])
    expect(page?.textContent).toContain('Only plans.')
    expect(page?.textContent).toContain('This chat shows you each request.')
    expect(page?.textContent).toContain('Takes effect with your next message.')

    const radio = (value: string) =>
      page?.querySelector<HTMLInputElement>(`input[value="${value}"]`)
    act(() => radio('plan')?.click())
    expect(options.pick).toHaveBeenCalledWith('mode', 'plan')
    act(() => radio('build')?.click())
    expect(options.pick).toHaveBeenLastCalledWith('mode', 'build')

    const fast = page?.querySelector<HTMLElement>('[aria-label="Fast mode"]')
    act(() => fast?.click())
    expect(options.pick).toHaveBeenLastCalledWith('fast-mode', false)

    const reset = [...(page?.querySelectorAll('button') ?? [])].find(
      (button) => button.textContent === "Use the settings' default",
    )
    act(() => reset?.click())
    expect(options.reset).toHaveBeenCalledTimes(1)
  })

  it('puts the reset before the notes, the line about requests last', () => {
    sheet(handle(), { running: true })
    act(() => modeRow()?.click())
    const page = document.querySelector<HTMLElement>('[role="dialog"]')
    const texts = [...(page?.querySelectorAll('p, button') ?? [])]
      .map((el) => el.textContent)
      .filter((text) =>
        [
          "Use the settings' default",
          'Takes effect with your next message.',
          'This chat shows you each request.',
        ].includes(text ?? ''),
      )
    expect(texts).toEqual([
      "Use the settings' default",
      'Takes effect with your next message.',
      'This chat shows you each request.',
    ])
  })

  it('offers no reset to a chat without a pick, and says what happens to requests', () => {
    sheet(handle({ ...opencode, chosen: false, asks: false }))
    act(() => modeRow()?.click())
    const page = document.querySelector<HTMLElement>('[role="dialog"]')
    // No approval gate in this sheet, so no Full to name.
    expect(page?.textContent).toContain('This chat shows you each request.')
    expect(page?.textContent).not.toContain('On Full')
    expect(page?.textContent).not.toContain("Use the settings' default")
  })

  it('stays usable while a turn runs, and is off with the composer', () => {
    sheet(handle(), { running: true })
    expect(modeRow()?.disabled).toBe(false)
    act(() => root?.unmount())
    sheet(handle(), { agentOptionsDisabled: true })
    expect(modeRow()?.disabled).toBe(true)
  })
})
