// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { resetFoldedGroups } from '@/lib/context-groups'
import type { Conversation } from '@/types/chat'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const engine = vi.hoisted(() => ({
  /** The usage of each account, by family. */
  usage: {} as Record<string, Record<string, unknown>>,
  defaults: {} as Record<string, string>,
  wait: undefined as unknown,
  context: null as unknown,
  calls: [] as [string, Record<string, unknown>][],
  observed: [] as { fn: string; target: string }[],
  handlers: new Map<string, (payload: unknown) => void>(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (id: string, payload: Record<string, unknown>) => {
      engine.calls.push([id, payload])
      if (id === 'harness::accounts::usage::read') {
        const harness = payload.harness as string
        const accounts = engine.usage[harness]
        if (!accounts) throw new Error('unknown_harness')
        return {
          harnesses: [
            {
              id: harness,
              accounts: Object.entries(accounts)
                .filter(([id]) => !payload.account || payload.account === id)
                .map(([id, usage]) => ({ id, usage })),
            },
          ],
        }
      }
      if (id === 'harness::accounts::list')
        return {
          harnesses: Object.entries(engine.defaults).map(([id, value]) => ({
            id,
            default: value,
          })),
        }
      if (id === 'harness::status') return { waiting_for_limit: engine.wait }
      if (id === 'state::get') return engine.context
      return { items: [] }
    },
    on: (id: string, handler: (payload: unknown) => void) => {
      engine.handlers.set(id, handler)
      return () => engine.handlers.delete(id)
    },
    observe: ({ function_id: fn }: { function_id: string }, target: string) => {
      const entry = { fn, target }
      engine.observed.push(entry)
      return () => engine.observed.splice(engine.observed.indexOf(entry), 1)
    },
  }),
}))

import { ChatContextPanel } from './ChatContextPanel'

const HOUR = 3_600_000
const usage = (week: number, fiveHours = 10, extra = {}) => ({
  as_of_ms: Date.now(),
  windows: [
    {
      kind: 'five_hour',
      used_percent: fiveHours,
      resets_at_ms: Date.now() + HOUR,
    },
    { kind: 'week', used_percent: week, resets_at_ms: Date.now() + 50 * HOUR },
  ],
  ...extra,
})

let root: Root | null = null
let view: HTMLElement
const settle = () =>
  act(async () => {
    for (let i = 0; i < 4; i += 1)
      await new Promise((resolve) => setTimeout(resolve, 0))
  })

async function render(
  extra: Partial<Conversation> = {},
  {
    active = true,
    claudeAccount,
  }: { active?: boolean; claudeAccount?: string } = {},
) {
  if (!root) {
    view = document.body.appendChild(document.createElement('div'))
    root = createRoot(view)
  }
  const conversation: Conversation = {
    id: 'main',
    title: 'main',
    model: null,
    messages: [],
    createdAt: 1,
    updatedAt: 1,
    ...extra,
  }
  await act(async () => {
    setChatCapabilitiesForTests({ accountUsage: true })
    root?.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={conversation}
          conversations={[conversation]}
          connectionState="connected"
          observers={[]}
          onDisposeObserver={() => {}}
          onOpenConversation={() => {}}
          shellAvailable={false}
          githubAvailable={false}
          active={active}
          claudeAccount={claudeAccount}
        />
      </TooltipProvider>,
    )
  })
  await settle()
}
const section = (label: string) =>
  view.querySelector<HTMLElement>(`section[aria-label="${label}"]`)
const limits = () => section('Limits')?.textContent ?? ''
const context = () => section('Context window')?.textContent ?? ''
const called = (fn: string) => engine.calls.filter(([id]) => id === fn)
const emit = async (fn: string, payload: unknown) => {
  const target = engine.observed.find((entry) => entry.fn === fn)?.target
  expect(target, fn).toBeDefined()
  await act(async () =>
    engine.handlers.get(target?.replace(/::tab$/, '') ?? '')?.(payload),
  )
}

beforeEach(() => {
  window.localStorage.clear()
  window.localStorage.setItem('iii-context-shown', '["limits","context"]')
  resetFoldedGroups()
  Object.assign(engine, {
    usage: {},
    defaults: {},
    wait: undefined,
    context: null,
    calls: [],
    observed: [],
  })
  engine.handlers.clear()
})
afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.innerHTML = ''
  setChatCapabilitiesForTests(null)
})

describe('the limits of a chat', () => {
  it.each(['claude-code', 'codex'])(
    'shows the week, and opened the five hours, for %s',
    async (harness) => {
      engine.usage = { [harness]: { default: usage(37, 85) } }
      await render({ harness })
      expect(limits()).toContain('This week · 63% left')
      expect(limits()).not.toContain('Five hours')
      const row = [
        ...(section('Limits')?.querySelectorAll('button') ?? []),
      ].find((el) => el.textContent?.includes('63% left'))
      await act(async () => row?.click())
      expect(limits()).toContain('Five hours · 15% left')
      expect(limits().split('starts again')).toHaveLength(3)
    },
  )

  it("shows the account the chat runs on, never another one's", async () => {
    engine.usage = { 'claude-code': { default: usage(37), work: usage(95) } }
    await render({ harness: 'claude-code' }, { claudeAccount: 'work' })
    expect(limits()).toContain('5% left')
    expect(called('harness::accounts::usage::read')[0]?.[1]).toEqual({
      harness: 'claude-code',
      account: 'work',
    })
  })

  it('takes the default account where the chat names none', async () => {
    engine.usage = { codex: { first: usage(10), second: usage(60) } }
    engine.defaults = { codex: 'second' }
    await render({ harness: 'codex' })
    expect(limits()).toContain('40% left')
  })

  it('has no row for an API key, nor before a first reading', async () => {
    await render({ model: 'anthropic::some-model' })
    expect(section('Limits')).toBeNull()
    engine.usage = { codex: { default: null } }
    await render({ harness: 'codex' })
    expect(section('Limits')).toBeNull()
  })

  it('says how old an old reading is', async () => {
    const as_of_ms = Date.now() - 40 * 60_000
    engine.usage = { codex: { default: usage(37, 10, { as_of_ms }) } }
    await render({ harness: 'codex' })
    expect(limits()).toContain('read 40 min ago')
  })

  it('drops a number of a window that began again', async () => {
    const read = usage(97)
    Object.assign(read.windows[1] ?? {}, { reset_since_read: true })
    engine.usage = { codex: { default: read } }
    await render({ harness: 'codex' })
    expect(limits()).toContain('This week · starts again now, not read yet')
    expect(limits()).not.toContain('3%')
  })

  it('reads nothing while its item is off or the panel is closed', async () => {
    engine.usage = { codex: { default: usage(37) } }
    await render({ harness: 'codex' }, { active: false })
    window.localStorage.setItem('iii-context-shown', '[]')
    act(() => root?.unmount())
    root = null
    resetFoldedGroups()
    await render({ harness: 'codex' })
    expect(called('harness::accounts::usage::read')).toEqual([])
    expect(called('harness::status')).toEqual([])
    expect(called('state::get')).toEqual([])
    expect(engine.observed.map(({ fn }) => fn)).not.toContain(
      'harness::accounts::on-changed',
    )
  })

  it('reads again when the accounts changed', async () => {
    engine.usage = { codex: { default: usage(37) } }
    await render({ harness: 'codex' })
    engine.usage = { codex: { default: usage(50) } }
    await emit('harness::accounts::on-changed', { harness: 'codex' })
    await vi.waitFor(() => expect(limits()).toContain('50% left'))
  })

  it('says when the chat goes on by itself, and when it only tries', async () => {
    const until_ms = Date.now() + HOUR
    engine.wait = { until_ms, provider_named: true }
    await render({ harness: 'codex', status: 'error' })
    expect(limits()).toMatch(/Goes on by itself at \d/)
    engine.wait = { until_ms, provider_named: false }
    await emit('harness::limits::on-changed', { session_id: 'main' })
    await vi.waitFor(() => expect(limits()).toMatch(/Tries again at \d/))
    engine.wait = undefined
    await emit('harness::limits::on-changed', { session_id: 'main' })
    await vi.waitFor(() => expect(section('Limits')).toBeNull())
  })
})

describe('the context of a chat', () => {
  const row = (total: number, extra = {}) => ({
    session_id: 'main',
    total,
    usable: 1_000_000,
    free: 1_000_000 - total,
    timestamp: total,
    ...extra,
  })
  const agent = { estimator: 'agent', provider: 'codex' }

  it('follows the live row', async () => {
    engine.context = row(91_325, {
      autocompact: { effective_tokens: 500_000 },
    })
    await render()
    expect(context()).toContain('91k of 1M')
    expect(context()).toContain('9% used')
    expect(context()).toContain('Auto-compact at 500k')
    await emit('state::on-changed', { new_value: row(850_000) })
    expect(context()).toContain('850k of 1M')
    // One that was sent earlier and arrives later.
    await emit('state::on-changed', { new_value: row(400_000) })
    expect(context()).toContain('850k of 1M')
  })

  it('goes down again after a compaction', async () => {
    engine.context = row(850_000)
    await render()
    await emit('state::on-changed', {
      new_value: row(30_000, { timestamp: 900_000, compacted: true }),
    })
    expect(context()).toContain('30k of 1M')
  })

  it('drops the number of the harness before', async () => {
    engine.context = row(91_325, agent)
    await render({ harness: 'codex' })
    expect(context()).toContain('91k of 1M')
    await render({ harness: 'claude-code' })
    expect(section('Context window')).toBeNull()
    await render()
    expect(section('Context window')).toBeNull()
  })

  it('has only the number where nobody said how much fits', async () => {
    engine.context = row(91_325, { usable: 0 })
    await render()
    expect(context()).toContain('91k tokens')
    expect(
      section('Context window')?.querySelector('[role="progressbar"]'),
    ).toBeNull()
  })
})
