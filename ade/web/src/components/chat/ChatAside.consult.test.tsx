// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SideChatConsult } from '@/lib/backend/side-chats'
import { forgetConsentForTests } from '@/lib/side-chat-consent'
import type { Conversation } from '@/types/chat'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  ctx: null as Record<string, unknown> | null,
  call: vi.fn(),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => mocks.ctx,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mocks.call }),
}))
vi.mock('./ChatContextPanel', () => ({ ChatContextPanel: () => null }))
vi.mock('./ModelPicker', () => ({
  ModelPicker: ({ onChange }: { onChange: (id: string) => void }) => (
    <button type="button" onClick={() => onChange('anthropic::claude-opus')}>
      Pick Opus
    </button>
  ),
}))
type Side = {
  gate?: ReactNode
  metaLine?: string | null
  locked?: { label: string; model?: string; agreed?: string | null }
}
let side: Side | undefined
vi.mock('./ChatView', () => ({
  ChatView: (props: { side?: Side }) => {
    side = props.side
    return <div>{props.side?.gate}</div>
  },
}))

import { ChatAside } from './ChatAside'

const chat = (id: string, sessionMetadata = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  hydrated: true,
  createdAt: 10,
  updatedAt: 10,
  sessionMetadata,
})
const main = { ...chat('main'), title: 'Webhook retries' }
const consulting = (id: string) =>
  chat(id, {
    side_chat_of: 'main',
    side_chat_consults: { harness: 'claude-code', name: 'Claude Code' },
  })
const LUNA: SideChatConsult = {
  model: 'gpt-6-luna',
  provider: 'openai',
  display_name: 'GPT-6 Luna',
  is_default: true,
  available: true,
  needs_yes: true,
  harness: 'claude-code',
  harness_name: 'Claude Code',
}

let root: Root | null = null
async function open(id: string) {
  const container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  await draw(id)
}
async function draw(id: string) {
  await act(async () =>
    root?.render(
      <TooltipProvider delay={0}>
        <ChatAside
          conversation={main}
          side="right"
          phone={false}
          sheetOpen={false}
          onSheetOpenChange={() => {}}
          request={{ seq: 1, tab: 'side-chat', openId: id }}
          observers={[]}
          onDisposeObserver={() => {}}
          pendingQuote={null}
          onPendingQuoteChange={() => {}}
          onJumpToMessage={() => {}}
          engineSideChats
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}
const settle = () =>
  act(async () => new Promise((resolve) => setTimeout(resolve, 0)))
const gate = () => document.querySelector('[data-side-chat-consult]')
const press = async (name: string, among = 'button') => {
  const all = [...document.querySelectorAll<HTMLElement>(among)]
  const found = all.find(
    (one) =>
      one.textContent === name || one.getAttribute('aria-label') === name,
  )
  if (!found) throw new Error(`no button ${name}`)
  await act(async () => found.click())
  await settle()
}
/** The side chat's menu, open. */
const menu = async () => {
  if (!document.querySelector('[role="menu"]')) await press('Side chat menu')
  return [...document.querySelectorAll('[role="menuitem"]')].map(
    (item) => item.textContent,
  )
}
const close = () => {
  act(() => root?.unmount())
  document.body.innerHTML = ''
}

beforeEach(() => {
  forgetConsentForTests()
  side = undefined
  mocks.call.mockReset()
  mocks.call.mockResolvedValue(LUNA)
  mocks.ctx = {
    conversations: [main, consulting('one'), consulting('two')],
    watchConversation: () => () => {},
    getDraftText: () => undefined,
    presentProviders: [{ id: 'openai', display_name: 'OpenAI' }],
    modelOptions: [],
    backend: { id: 'real' },
  }
})
afterEach(close)

// Prevents: a side chat of a Claude Code conversation whose first message is
// always refused, because nobody was asked.
describe('a side chat that consults its conversation', () => {
  it('asks by name before anything can be sent, and a tap is the yes', async () => {
    await open('one')
    expect(gate()?.textContent).toContain('Let OpenAI read this conversation?')
    expect(gate()?.textContent).toContain('GPT-6 Luna from OpenAI')
    expect(gate()?.textContent).toContain(
      "with Claude Code's commands and what they returned",
    )
    expect(side?.locked).toMatchObject({ label: 'GPT-6 Luna', agreed: null })
    expect(document.querySelector('[role="status"].sr-only')?.textContent).toBe(
      'Let OpenAI read this conversation?',
    )
    // Nothing is chosen for the person: no button has the focus.
    expect(gate()?.contains(document.activeElement)).toBe(false)

    await press('Allow OpenAI')
    expect(gate()).toBeNull()
    expect(side?.gate).toBeNull()
    expect(side?.locked?.agreed).toBe('openai')
    expect(side?.metaLine).toBe('GPT-6 Luna from OpenAI reads the conversation')
    expect(mocks.call.mock.calls).toEqual([
      ['harness::side-chat::consult', { session_id: 'one' }],
    ])
  })

  it('asks once for each provider', async () => {
    await open('one')
    await press('Allow OpenAI')
    close()
    await open('two')
    expect(gate()).toBeNull()
    expect(side?.locked?.agreed).toBe('openai')

    close()
    mocks.call.mockResolvedValue({ ...LUNA, model: 'grok-5', provider: 'xai' })
    await open('two')
    expect(gate()?.textContent).toContain('read this conversation?')
    expect(side?.locked?.agreed).toBeNull()
  })

  it('asks nobody where the company has the conversation already', async () => {
    mocks.call.mockResolvedValue({
      ...LUNA,
      model: 'claude-opus',
      provider: 'anthropic',
      needs_yes: false,
    })
    await open('one')
    expect(gate()).toBeNull()
    expect(side?.locked?.agreed).toBeNull()
  })

  it('says first that its model is not there, and takes another one', async () => {
    mocks.call.mockResolvedValue({
      ...LUNA,
      display_name: undefined,
      available: false,
    })
    await open('one')
    expect(gate()?.textContent).toContain('is not available')
    expect(document.body.textContent).not.toContain('Allow')

    mocks.call.mockResolvedValue({
      ...LUNA,
      model: 'claude-opus',
      provider: 'anthropic',
      needs_yes: false,
    })
    await press('Pick Opus')
    expect(mocks.call).toHaveBeenLastCalledWith('harness::side-chat::consult', {
      session_id: 'one',
      model: 'claude-opus',
      provider: 'anthropic',
    })
    expect(gate()).toBeNull()
  })

  it('goes on by itself once the missing model is there', async () => {
    mocks.call.mockResolvedValue({ ...LUNA, available: false })
    await open('one')
    expect(gate()?.textContent).toContain('GPT-6 Luna is not available')
    mocks.call.mockResolvedValue(LUNA)
    mocks.ctx = {
      ...mocks.ctx,
      modelOptions: [{ id: 'openai::gpt-6-luna', label: 'GPT-6 Luna' }],
    }
    await draw('one')
    expect(gate()?.textContent).toContain('Let OpenAI read')
    await settle()
    expect(mocks.call).toHaveBeenCalledTimes(2)
  })

  it('offers the choice in the menu once nothing is open, and ends it', async () => {
    await open('one')
    expect(await menu()).not.toContain('Choose another model')
    await press('Allow OpenAI')
    const items = await menu()
    expect(items).toContain('Choose another model')
    await press('Choose another model', '[role="menuitem"]')
    expect(gate()?.textContent).toContain('Who answers here?')
    await press('Keep GPT-6 Luna')
    expect(gate()).toBeNull()
  })

  it('keeps an unanswered one with words typed in it', async () => {
    mocks.ctx = { ...mocks.ctx, getDraftText: () => 'Why five?' }
    await open('one')
    await press('Back to context')
    expect(mocks.call.mock.calls.map(([id]) => id)).toEqual([
      'harness::side-chat::consult',
    ])
  })

  it('asks again after an error', async () => {
    mocks.call.mockRejectedValue(new Error('timeout'))
    await open('one')
    expect(gate()?.textContent).toContain('timeout')
    mocks.call.mockResolvedValue(LUNA)
    await press('Retry')
    expect(gate()?.textContent).toContain('Let OpenAI read')
  })

  it('offers no Keep, which the harness refuses', async () => {
    await open('one')
    expect(await menu()).toEqual(['Summarize for the main chat', 'Delete…'])
    expect(
      document.querySelector('[data-side-chat-strip]')?.textContent,
    ).toContain('Reads this Claude Code conversation')
  })

  it('leaves a fork as it is', async () => {
    const lock = { model: 'claude-opus-5-5', provider: 'anthropic' }
    const fork = chat('fork', { side_chat_of: 'main', side_chat_lock: lock })
    mocks.ctx = { ...mocks.ctx, conversations: [main, fork] }
    await open('fork')
    expect(mocks.call).not.toHaveBeenCalled()
    expect(side?.gate).toBeUndefined()
    expect(side?.locked).not.toHaveProperty('agreed')
  })
})
