// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { AgentOptionsView } from '@/lib/backend/acp-options'
import { Composer } from '../Composer'
import { AgentOptionsMenu, agentOptionsLabel } from './AgentOptionsMenu'
import type { AgentOptionsHandle } from './use-agent-options'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

const codex: AgentOptionsView = {
  rev: 3,
  options: [
    {
      id: 'mode',
      name: 'Mode',
      description: null,
      type: 'select',
      permission: true,
      value: 'agent',
      values: [
        {
          value: 'read-only',
          name: 'Read only',
          description: 'Asks before it edits.',
        },
        {
          value: 'agent',
          name: 'Auto review',
          description: 'Edits in the workspace.',
        },
      ],
    },
    {
      id: 'collaboration_mode',
      name: 'Collaboration',
      description: null,
      type: 'select',
      permission: true,
      value: 'default',
      values: [
        { value: 'default', name: 'Default', description: null },
        { value: 'plan', name: 'Plan', description: 'Plans before it acts.' },
      ],
    },
    {
      id: 'fast-mode',
      name: 'Fast mode',
      description: 'Answers sooner.',
      type: 'boolean',
      permission: false,
      value: false,
      values: [],
    },
  ],
  chosen: false,
  asks: false,
  autoAllow: true,
}

function withValue(
  view: AgentOptionsView,
  id: string,
  value: string | boolean,
): AgentOptionsView {
  return {
    ...view,
    options: view.options.map((o) => (o.id === id ? { ...o, value } : o)),
  }
}

function handle(
  view: AgentOptionsView = codex,
  extra: Partial<AgentOptionsHandle> = {},
): AgentOptionsHandle {
  return {
    view,
    pending: null,
    error: null,
    refresh: vi.fn(),
    pick: vi.fn(),
    reset: vi.fn(),
    ...extra,
  }
}

describe('agentOptionsLabel', () => {
  it("names the mode, and the collaboration mode when it is not 'default'", () => {
    expect(agentOptionsLabel(codex)).toBe('Auto review')
    expect(
      agentOptionsLabel(withValue(codex, 'collaboration_mode', 'plan')),
    ).toBe('Auto review · Plan')
  })

  it('reads Options for an agent with no permission option', () => {
    expect(
      agentOptionsLabel({ ...codex, options: codex.options.slice(2) }),
    ).toBe('Options')
  })

  it('says when the agent no longer offers the value', () => {
    expect(agentOptionsLabel(withValue(codex, 'mode', 'plan'))).toBe(
      'plan (no longer offered)',
    )
  })
})

const roots: Root[] = []
afterEach(async () => {
  for (const root of roots.splice(0)) await act(async () => root.unmount())
  document.body.replaceChildren()
})

async function mount(node: React.ReactNode) {
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  roots.push(root)
  await act(async () => root.render(node))
  return container
}

const trigger = () =>
  document.querySelector<HTMLButtonElement>('button[aria-label^="Agent mode"]')

async function open(
  options: AgentOptionsHandle,
  { running = false }: { running?: boolean } = {},
) {
  await mount(<AgentOptionsMenu options={options} running={running} />)
  await act(async () => {
    // A Base UI menu trigger opens on the click (jsdom has no pointer
    // type for the mousedown path).
    trigger()?.click()
  })
  return document.querySelector<HTMLElement>('[role="menu"]')
}

const row = (name: string) =>
  [...document.querySelectorAll<HTMLElement>('[role^="menuitem"]')].find((el) =>
    el.textContent?.startsWith(name),
  )

describe('AgentOptionsMenu', () => {
  it('is named by its label', async () => {
    await mount(
      <AgentOptionsMenu
        options={handle(withValue(codex, 'collaboration_mode', 'plan'))}
        running={false}
      />,
    )
    expect(trigger()?.getAttribute('aria-label')).toBe(
      'Agent mode: Auto review · Plan',
    )
  })

  it('lists each select as a labelled radio group with its descriptions, a boolean as a box', async () => {
    const options = handle()
    const menu = await open(options)
    expect(options.refresh).toHaveBeenCalledTimes(1)
    const groups = [
      ...(menu?.querySelectorAll<HTMLElement>('[role="group"]') ?? []),
    ].filter((group) => group.querySelector('[role="menuitemradio"]'))
    const labelOf = (group: HTMLElement) =>
      document.getElementById(group.getAttribute('aria-labelledby') ?? '')
        ?.textContent
    expect(groups.map(labelOf)).toEqual(['Mode', 'Collaboration'])
    expect(row('Auto review')?.getAttribute('role')).toBe('menuitemradio')
    expect(row('Auto review')?.getAttribute('aria-checked')).toBe('true')
    expect(row('Auto review')?.textContent).toContain('Edits in the workspace.')
    const fast = row('Fast mode')
    expect(fast?.getAttribute('role')).toBe('menuitemcheckbox')
    expect(fast?.getAttribute('aria-checked')).toBe('false')
    expect(fast?.querySelector('[data-menu-checkbox]')).toBeTruthy()
    await act(async () => fast?.click())
    expect(options.pick).toHaveBeenCalledWith('fast-mode', true)
  })

  it('picking_the_mode_it_is_in_counts', async () => {
    const options = handle()
    await open(options)
    await act(async () => row('Auto review')?.click())
    expect(options.pick).toHaveBeenCalledWith('mode', 'agent')
    await act(async () => row('Plan')?.click())
    expect(options.pick).toHaveBeenLastCalledWith('collaboration_mode', 'plan')
  })

  it('shows a value no longer offered as checked and out of reach', async () => {
    await open(handle(withValue(codex, 'mode', 'plan')))
    const gone = row('plan (no longer offered)')
    expect(gone?.getAttribute('aria-checked')).toBe('true')
    expect(gone?.getAttribute('aria-disabled')).toBe('true')
  })

  it('says what happens to requests, and when a change applies', async () => {
    const menu = await open(handle())
    expect(menu?.textContent).toContain(
      'acp-client allows every request in this chat. Pick a mode to be asked.',
    )
    expect(menu?.textContent).not.toContain('Takes effect')
    expect(row("Use the settings' default")).toBeUndefined()
  })

  it('a chat with a pick shows each request, and can go back to the default', async () => {
    const options = handle({ ...codex, chosen: true, asks: true })
    const menu = await open(options, { running: true })
    expect(menu?.textContent).toContain('This chat shows you each request.')
    expect(menu?.textContent).not.toContain('acp-client allows')
    expect(menu?.textContent).toContain('Takes effect with your next message.')
    await act(async () => row("Use the settings' default")?.click())
    expect(options.reset).toHaveBeenCalledTimes(1)
  })

  it('picks with Enter on the checked row, and Escape gives focus back to the pill', async () => {
    const options = handle()
    await open(options)
    const checked = row('Auto review')
    await act(async () => {
      checked?.focus()
      checked?.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
      )
    })
    expect(options.pick).toHaveBeenCalledWith('mode', 'agent')
    await act(async () => {
      document.activeElement?.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
      )
    })
    expect(document.querySelector('[role="menu"]')).toBeNull()
    expect(document.activeElement).toBe(trigger())
  })

  it('stays open on a reset, so a refused one shows its alert', async () => {
    const options = handle({ ...codex, chosen: true })
    await open(options)
    await act(async () => row("Use the settings' default")?.click())
    expect(options.reset).toHaveBeenCalledTimes(1)
    expect(document.querySelector('[role="menu"]')).not.toBeNull()
  })

  it('shows a refused change as an alert', async () => {
    const menu = await open(handle(codex, { error: 'unknown value' }))
    expect(menu?.querySelector('[role="alert"]')?.textContent).toBe(
      'unknown value',
    )
  })
})

describe('the composer', () => {
  async function composer(
    extra: Partial<React.ComponentProps<typeof Composer>>,
  ) {
    return mount(
      <Composer
        model="acp-codex/gpt"
        modelOptions={[{ id: 'acp-codex/gpt', label: 'GPT' }]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={vi.fn()}
        externalInput={false}
        showMemoryBank
        memoryBank={null}
        onMemoryBankChange={vi.fn()}
        agentOptions={handle()}
        {...extra}
      />,
    )
  }

  it('puts the pill after the memory picker, folding to its icon', async () => {
    const container = await composer({})
    const bar = container.querySelector('.composer-desktop-toolbar')
    const pill = bar?.querySelector('button[aria-label^="Agent mode"]')
    const memory = bar?.querySelector('[aria-label="memory bank"]')
    expect(pill?.getAttribute('aria-label')).toBe('Agent mode: Auto review')
    expect(
      memory &&
        pill &&
        memory.compareDocumentPosition(pill) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy()
    expect(pill?.closest('.composer-fold')?.getAttribute('data-fold')).toBe(
      'agent-options',
    )
    expect(pill?.querySelector('.composer-fold-label')?.textContent).toBe(
      'Auto review',
    )
  })

  it('stays usable while a turn runs, and is off with the composer', async () => {
    const running = await composer({ isStreaming: true })
    expect(
      running.querySelector<HTMLButtonElement>(
        '.composer-desktop-toolbar button[aria-label^="Agent mode"]',
      )?.disabled,
    ).toBe(false)
    await act(async () => roots.pop()?.unmount())
    const blocked = await composer({ blocked: true })
    expect(
      blocked.querySelector<HTMLButtonElement>(
        '.composer-desktop-toolbar button[aria-label^="Agent mode"]',
      )?.disabled,
    ).toBe(true)
  })

  it('has no pill without options', async () => {
    const container = await composer({ agentOptions: null })
    expect(container.querySelector('[aria-label^="Agent mode"]')).toBeNull()
  })
})
