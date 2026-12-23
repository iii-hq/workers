// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { AgentEntry } from '@/lib/backend/directory-prompts'
import { getPanelContext, resetPanelContextForTests } from '@/lib/panel-context'
import { AgentProfilePicker } from './AgentProfilePicker'
import {
  DEFAULT_SYSTEM_PROMPT_STATE,
  withAgentChoice,
} from './system-prompt-selection'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const profile = (id: string, kit?: string, hidden = false): AgentEntry => ({
  id,
  name: id,
  description: `${id} profile.`,
  logo: null,
  icon: null,
  model: null,
  skill_count: null,
  hidden,
  source: kit ? { kind: 'kit', kit } : { kind: 'local' },
  modified_at: '2026-10-21T00:00:00.000Z',
})

let root: Root | null = null

afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.innerHTML = ''
  resetPanelContextForTests()
})

/** The composer's agent picker, opened, with one kit that has an update. */
function render(selected: string) {
  const container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
  act(() =>
    root?.render(
      <TooltipProvider>
        <AgentProfilePicker
          systemPrompt={withAgentChoice(DEFAULT_SYSTEM_PROMPT_STATE, selected)}
          onSystemPromptChange={() => {}}
          agentEntries={[
            profile('lead', 'acme/team'),
            profile('reviewer', 'acme/team'),
            profile('worker', 'acme/team', true),
            profile('solo'),
          ]}
          kitUpdates={[
            {
              kit: 'acme/team',
              current: '1.1.0',
              available: '1.2.0',
              major: false,
            },
          ]}
        />
      </TooltipProvider>,
    ),
  )
  const trigger = container.querySelector<HTMLButtonElement>(
    '.composer-agent-trigger',
  )
  act(() => trigger?.click())
  return document.body
}

const updateActions = (view: HTMLElement) => [
  ...view.querySelectorAll<HTMLButtonElement>(
    'button[aria-label^="Update the "]',
  ),
]

describe('AgentProfilePicker kit updates', () => {
  it('offers Update on every visible profile of the kit, the chosen one too', () => {
    const view = render('lead')

    // `worker` is hidden and `solo` has no kit.
    expect(
      updateActions(view).map((button) => button.getAttribute('aria-label')),
    ).toEqual([
      'Update the acme/team kit to 1.2.0',
      'Update the acme/team kit to 1.2.0',
    ])
    const reviewer = view.querySelector(
      '[aria-label="Use reviewer agent profile"]',
    )
    const note = document.getElementById(
      reviewer?.getAttribute('aria-describedby') ?? '',
    )
    expect(note?.textContent).toBe('Update 1.2.0 available')
    expect(view.textContent).not.toContain('Review update')
  })

  it('opens the kit in Agents & Skills → Kits', () => {
    const view = render('lead')

    act(() => updateActions(view)[1]?.click())

    expect(getPanelContext('directory')?.context).toEqual({
      collection: 'kits',
      kit: 'acme/team',
    })
  })
})
