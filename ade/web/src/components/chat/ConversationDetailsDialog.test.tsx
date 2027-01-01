// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedClaudeAccountsForTests } from '@/lib/backend/claude-accounts'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { ConversationDetailsDraft } from '@/lib/conversation-details'
import { regenerateTitle } from '@/lib/title-regeneration'
import {
  splitsFixture,
  usageFixture,
} from '@/stories/fixtures/claude-accounts-fixtures'
import { ConversationDetailsDialog } from './ConversationDetailsDialog'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('@/lib/title-regeneration', () => ({ regenerateTitle: vi.fn() }))

const NOW = 1_000_000

const conversation = {
  title: 'Webhook retries',
  projectId: 'prj_web',
  sessionMetadata: {},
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
  const draw = (more: typeof props = {}) =>
    act(() => {
      root?.render(
        <TooltipProvider delay={0}>
          <ConversationDetailsDialog
            open
            conversation={conversation}
            onOpenChange={onOpenChange}
            onSave={onSave}
            projects={projects}
            {...props}
            {...more}
          />
        </TooltipProvider>,
      )
    })
  draw()
  return { onSave, onOpenChange, draw }
}

const dialog = () =>
  document.body.querySelector('[role="dialog"]') as HTMLElement
const field = (name: string) =>
  dialog().querySelector(`[name="${name}"]`) as HTMLInputElement
const button = (text: string) =>
  [...dialog().querySelectorAll('button')].find(
    (b) => b.textContent?.trim() === text,
  ) as HTMLButtonElement | undefined

function type(el: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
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
  it('edits the name and the project, and no description of an older chat', () => {
    render({
      conversation: {
        ...conversation,
        sessionMetadata: {
          description_by: 'agent',
          description_history: [{ text: 'Mapping every sender', by: 'agent' }],
        },
      },
    })
    const text = dialog().textContent ?? ''
    expect(text).toContain('Conversation details')
    expect(text).toContain(
      'A new conversation gets its name by itself. One you type here stays.',
    )
    expect(text).toContain('Project')
    expect(text).not.toMatch(/description|agent|Mapping every sender/i)
    expect(dialog().querySelector('textarea, [role="switch"]')).toBeNull()
    expect(field('conversation-title').value).toBe('Webhook retries')
  })

  it('hides the project without projects', () => {
    render({ projects: undefined })
    expect(dialog().querySelector('[aria-label="Project"]')).toBeNull()
  })

  it('saves the name and closes', async () => {
    const { onSave, onOpenChange } = render()
    type(field('conversation-title'), 'Retries')
    await act(async () => {
      button('Save')?.click()
    })
    expect(onSave).toHaveBeenCalledWith({
      title: 'Retries',
      projectId: 'prj_web',
    })
    expect(onOpenChange).toHaveBeenCalledWith(false)
  })

  // Prevents: an old title or project written back, and the title as one the
  // person typed, by a save that was about something else.
  it('leaves alone what changed elsewhere while it was open', async () => {
    const { onSave, draw } = render()
    const elsewhere = { title: 'Retry queue', projectId: 'none' }
    draw({ conversation: { ...conversation, ...elsewhere } })
    await act(async () => button('Save')?.click())
    expect(onSave).toHaveBeenLastCalledWith(elsewhere)

    // What they typed counts, also over the newer one.
    type(field('conversation-title'), 'Retries')
    await act(async () => button('Save')?.click())
    expect(onSave).toHaveBeenLastCalledWith({ ...elsewhere, title: 'Retries' })
  })

  it('keeps the dialog open on an error', async () => {
    const failing = vi.fn(() => Promise.reject(new Error('engine said no')))
    render({ onSave: failing })
    type(field('conversation-title'), 'Retries')
    await act(async () => {
      button('Save')?.click()
    })
    expect(dialog().querySelector('[role="alert"]')?.textContent).toContain(
      'engine said no',
    )
  })
})

describe('Regenerate title', () => {
  afterEach(() => setChatCapabilitiesForTests(null))

  it('writes the title again, but never throws away an edit', async () => {
    setChatCapabilitiesForTests({ regenerateTitle: true })
    const { onOpenChange } = render({
      conversation: { ...conversation, id: 'c1' },
    })
    type(field('conversation-title'), 'Retries')
    await act(async () => button('Regenerate title')?.click())
    expect(regenerateTitle).not.toHaveBeenCalled()
    expect(dialog().querySelector('[role="alert"]')?.textContent).toContain(
      'Save or undo your changes first.',
    )
    type(field('conversation-title'), 'Webhook retries')
    await act(async () => button('Regenerate title')?.click())
    expect(regenerateTitle).toHaveBeenCalledWith('c1')
    expect(onOpenChange).toHaveBeenCalledWith(false)
  })

  it.each([
    ['for a sub-agent', true, { parentId: 'c0' }],
    ['by an older harness', false, {}],
  ])('is not offered %s', (_when, able, extra) => {
    setChatCapabilitiesForTests({ regenerateTitle: able })
    render({ conversation: { ...conversation, id: 'c1', ...extra } })
    expect(button('Regenerate title')).toBeUndefined()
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
