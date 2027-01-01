// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedClaudeAccountsForTests } from '@/lib/backend/claude-accounts'
import type { ChatProject } from '@/lib/backend/projects'
import type { ConversationDetailsDraft } from '@/lib/conversation-details'
import {
  splitsFixture,
  usageFixture,
} from '@/stories/fixtures/claude-accounts-fixtures'
import { ConversationDetailsDialog } from './ConversationDetailsDialog'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const NOW = 1_000_000

const conversation = {
  title: 'Webhook retries',
  description: 'Backoff with jitter for failed deliveries, then a PR',
  descriptionBy: 'agent' as const,
  descriptionAtMs: NOW - 120_000,
  projectId: 'prj_web',
  sessionMetadata: {
    description_history: [
      {
        text: 'Mapping every webhook sender',
        by: 'agent',
        at_ms: NOW - 540_000,
      },
      { text: 'My own words', by: 'user', at_ms: NOW - 660_000 },
    ],
  },
}

const projects: ChatProject[] = [
  {
    id: 'prj_web',
    name: 'acme-web',
    color: 'blue',
    folders: ['/w'],
    created_at_ms: 0,
    updated_at_ms: 0,
  },
]

let root: Root | null = null
let host: HTMLElement | null = null

function render(
  props: Partial<Parameters<typeof ConversationDetailsDialog>[0]> = {},
) {
  const onSave = vi.fn<(draft: ConversationDetailsDraft) => Promise<void>>(() =>
    Promise.resolve(),
  )
  const onOpenChange = vi.fn()
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  act(() => {
    root?.render(
      <TooltipProvider delay={0}>
        <ConversationDetailsDialog
          open
          conversation={conversation}
          onOpenChange={onOpenChange}
          onSave={onSave}
          projects={projects}
          agentSwitch
          now={NOW}
          {...props}
        />
      </TooltipProvider>,
    )
  })
  return { onSave, onOpenChange }
}

const dialog = () =>
  document.body.querySelector('[role="dialog"]') as HTMLElement
const field = (name: string) =>
  dialog().querySelector(`[name="${name}"]`) as
    | HTMLInputElement
    | HTMLTextAreaElement
const button = (text: string) =>
  [...dialog().querySelectorAll('button')].find(
    (b) => b.textContent?.trim() === text,
  ) as HTMLButtonElement | undefined

function type(el: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const proto =
    el instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype
  const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set
  act(() => {
    setter?.call(el, value)
    el.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
})

describe('Conversation details (§1.3.5)', () => {
  it('shows every element of the spec, with the exact copy', () => {
    render()
    const text = dialog().textContent ?? ''
    expect(text).toContain('Conversation details')
    expect(text).toContain(
      'Yours. The agent names a new conversation once, from its first message; it never renames one you named.',
    )
    expect(text).toContain('by agent · 2m')
    expect(text).toContain('Let the agent keep it up to date')
    expect(text).toContain(
      'It updates the description inside the turn it is already running, never with a turn of its own. Editing it yourself turns this off.',
    )
    expect(text).toContain('Recent descriptions')
    expect(text).toContain('Mapping every webhook sender')
    expect(text).toContain('you')
    expect(text).toContain('Project')
    expect(field('conversation-title').value).toBe('Webhook retries')
  })

  it('hides the switch and the project without them', () => {
    render({ agentSwitch: false, projects: undefined })
    const text = dialog().textContent ?? ''
    expect(text).not.toContain('Let the agent keep it up to date')
    expect(dialog().querySelector('[aria-label="Project"]')).toBeNull()
  })

  it('typing a description turns the agent off and saves it all at once', async () => {
    const { onSave, onOpenChange } = render()
    type(field('conversation-title'), 'Retries')
    type(field('conversation-description'), 'Written by me')
    // The pill goes: the text is no longer the agent's.
    expect(dialog().textContent).not.toContain('by agent')
    const toggle = dialog().querySelector('[role="switch"]')
    expect(toggle?.getAttribute('aria-checked')).toBe('false')
    await act(async () => {
      button('Save')?.click()
    })
    expect(onSave).toHaveBeenCalledWith({
      title: 'Retries',
      description: 'Written by me',
      agentKeepsIt: false,
      projectId: 'prj_web',
    })
    expect(onOpenChange).toHaveBeenCalledWith(false)
  })

  it("a recent description goes into the field as the user's edit", () => {
    render()
    act(() => {
      ;[...dialog().querySelectorAll('button')]
        .find((b) => b.textContent?.includes('My own words'))
        ?.click()
    })
    expect(field('conversation-description').value).toBe('My own words')
  })

  it('counts from 120 characters and keeps the dialog open on an error', async () => {
    const failing = vi.fn(() => Promise.reject(new Error('engine said no')))
    render({ onSave: failing })
    type(field('conversation-description'), 'x'.repeat(125))
    expect(dialog().textContent).toContain('125/140')
    await act(async () => {
      button('Save')?.click()
    })
    expect(dialog().querySelector('[role="alert"]')?.textContent).toContain(
      'engine said no',
    )
  })
})

describe('the Claude Code account row (§4.3.5)', () => {
  const claudeCode = { ...conversation, model: 'claude-code::claude-opus-4-5' }
  const row = () => dialog().querySelector('[data-conversation-account]')
  const resolution = () =>
    dialog().querySelector('[data-account-resolution]') as HTMLElement | null

  afterEach(() => seedClaudeAccountsForTests(null))

  it('says where a claude-code conversation runs, with a select', () => {
    seedClaudeAccountsForTests({
      usage: usageFixture(NOW),
      splits: splitsFixture(NOW),
    })
    render({ conversation: claudeCode })
    expect(row()?.textContent).toContain('Claude Code account')
    expect(resolution()?.dataset.accountResolution).toBe('global')
    expect(resolution()?.textContent).toBe(
      'Runs on Work, the global account, because acme-web follows the global.',
    )
    expect(row()?.querySelector('button')).not.toBeNull()
  })

  it("reads a conversation's own pin", () => {
    seedClaudeAccountsForTests({ usage: usageFixture(NOW) })
    render({
      conversation: {
        ...claudeCode,
        sessionMetadata: { claude_account: 'personal' },
      },
    })
    expect(resolution()?.textContent).toBe(
      'Runs on Personal, pinned for this conversation.',
    )
  })

  it('is text only in a side chat', () => {
    seedClaudeAccountsForTests({ usage: usageFixture(NOW) })
    render({ conversation: claudeCode, sideChat: true })
    expect(resolution()?.textContent).toContain('Runs on Work')
    expect(row()?.querySelector('button')).toBeNull()
  })

  // Turns sent through harness::send by another client, sub-agents: no
  // metadata.model, but the chip shows, so the row must too.
  it("reads a conversation without a model from its last reply's provider", () => {
    seedClaudeAccountsForTests({ usage: usageFixture(NOW) })
    render({
      conversation: {
        ...conversation,
        model: null,
        messages: [
          {
            id: 'a1',
            role: 'assistant',
            content: 'Done',
            model: 'claude-opus-4-5',
            provider: 'claude-code',
            createdAt: NOW,
          },
        ],
      },
    })
    expect(resolution()?.textContent).toContain('Runs on Work')
  })

  it("follows the chat's provider when it hands one", () => {
    seedClaudeAccountsForTests({ usage: usageFixture(NOW) })
    render({ conversation, provider: 'claude-code' })
    expect(resolution()?.textContent).toContain('Runs on Work')
    act(() => root?.unmount())
    host?.remove()
    render({ conversation: claudeCode, provider: 'openai' })
    expect(row()).toBeNull()
  })

  // Opened from the sidebar, the dialog resolves a locked conversation itself.
  it("reads a sub-agent on its parent's account and a side chat on its lock", () => {
    seedClaudeAccountsForTests({ usage: usageFixture(NOW) })
    render({
      conversation: { ...claudeCode, parentId: 'parent' },
      conversations: [
        {
          id: 'parent',
          title: 'Parent',
          model: null,
          messages: [],
          createdAt: 0,
          updatedAt: 0,
          sessionMetadata: { claude_account: 'personal' },
        },
      ],
    })
    expect(resolution()?.textContent).toBe(
      "Runs on Personal, its conversation's account.",
    )
    expect(row()?.querySelector('button')).toBeNull()
    act(() => root?.unmount())
    host?.remove()
    render({
      conversation: {
        ...claudeCode,
        sessionMetadata: {
          side_chat_of: 'root',
          side_chat_lock: { model: 'claude-code::x', account: 'personal' },
        },
      },
    })
    expect(resolution()?.textContent).toBe(
      "Runs on Personal, locked to its conversation's account.",
    )
  })

  // Another client wrote "global" in a project that follows the global (or
  // in no project): the select reads it as the global choice, not "global".
  it.each([
    ['a project that follows the global', 'prj_web'],
    ['no project', undefined],
  ])('labels "global" as the global choice in %s', (_, projectId) => {
    seedClaudeAccountsForTests({ usage: usageFixture(NOW) })
    render({
      conversation: {
        ...claudeCode,
        projectId,
        sessionMetadata: { claude_account: 'global' },
      },
    })
    // The trigger's text, then its chevron.
    expect(row()?.querySelector('button')?.textContent).toMatch(
      /^Global \(Work\)\W*$/,
    )
    expect(resolution()?.textContent).toBe('Runs on Work, the global account.')
  })

  it('is absent for other providers and short of the whole feature (§4.3.6)', () => {
    seedClaudeAccountsForTests({ usage: usageFixture(NOW) })
    render({ conversation: { ...conversation, model: 'openai::gpt-5.4' } })
    expect(row()).toBeNull()
    act(() => root?.unmount())
    host?.remove()
    seedClaudeAccountsForTests({ usage: usageFixture(NOW), gate: 'update' })
    render({ conversation: claudeCode })
    expect(row()).toBeNull()
  })
})

describe('on a phone', () => {
  const row = (page: string) =>
    dialog().querySelector<HTMLButtonElement>(
      `[data-details-row="${page}"] button`,
    )
  const title = () => dialog().querySelector('h2')?.textContent
  const press = (el: Element | null | undefined) =>
    act(async () => (el as HTMLElement | null | undefined)?.click())
  const option = (text: string) =>
    [...dialog().querySelectorAll('label')].find((l) =>
      l.textContent?.startsWith(text),
    )

  beforeEach(() => {
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query.includes('max-width'),
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
  })
  afterEach(() => vi.unstubAllGlobals())

  it('opens a page per detail, comes back, and saves them together', async () => {
    const { onSave } = render()
    expect(title()).toBe('Conversation details')
    type(field('conversation-title'), 'Retry policy')

    await press(row('project'))
    expect(title()).toBe('Project')
    await press(option('No project'))
    await press(dialog().querySelector('[aria-label="Back"]'))
    expect(title()).toBe('Conversation details')
    expect(row('project')?.textContent).toContain('No project')
    expect(field('conversation-title').value).toBe('Retry policy')

    await press(button('Save'))
    expect(onSave).toHaveBeenCalledWith(
      expect.objectContaining({ title: 'Retry policy', projectId: 'none' }),
    )
  })

  it('writes the permissions on Save, and only when they changed', async () => {
    const onChange = vi.fn(async () => {})
    const { onSave } = render({ permissions: { mode: 'auto', onChange } })
    await press(row('permissions'))
    await press(option('Manual'))
    expect(onChange).not.toHaveBeenCalled()
    await press(button('Save'))
    expect(onSave).toHaveBeenCalledTimes(1)
    expect(onChange).toHaveBeenCalledExactlyOnceWith('manual')
  })

  it('asks before Full, and Cancel there keeps the mode', async () => {
    const onChange = vi.fn(async () => {})
    render({ permissions: { mode: 'auto', onChange } })
    await press(row('permissions'))
    await press(option('Full'))
    expect(title()).toBe('Enable full permissions')
    await press(button('Cancel'))
    expect(title()).toBe('Permissions')
    await press(button('Save'))
    expect(onChange).not.toHaveBeenCalled()
  })
})
