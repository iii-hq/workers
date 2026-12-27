// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { LimitsRunOn } from '@/hooks/use-chat-limits'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { resetFoldedGroups } from '@/lib/context-groups'
import type { Conversation } from '@/types/chat'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

/** What each family runs, as its workers and `harness::accounts::list` say. */
const RUNS: Record<string, string[]> = vi.hoisted(() => ({
  'claude-code': ['iii', 'claude-code', 'tmux'],
  codex: ['openai-codex', 'acp-codex'],
}))
const engine = vi.hoisted(() => ({
  /** The usage of each account, by family. */
  usage: {} as Record<string, Record<string, unknown>>,
  defaults: {} as Record<string, string>,
  harnesses: [] as unknown[],
  /** Answers `harness::accounts::list` in the place of the above. */
  hold: null as (() => Promise<unknown>) | null,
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
      if (id === 'harness::harnesses::list')
        return { default: 'iii', harnesses: engine.harnesses }
      if (id === 'harness::accounts::list' && engine.hold) return engine.hold()
      if (id === 'harness::accounts::list')
        return {
          contract: 1,
          harnesses: Object.entries(engine.usage).map(([id, accounts]) => ({
            id,
            runs: RUNS[id] ?? [id],
            default: engine.defaults[id] ?? 'default',
            accounts: Object.entries(accounts).map(([id, usage]) => ({
              id,
              usage,
            })),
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

/** The rows of `harness::harnesses::list` that matter here. */
const HARNESSES = [
  { id: 'iii', state: 'ready', account_family: 'claude-code' },
  { id: 'acp-codex', state: 'ready', account_family: 'codex' },
  { id: 'claude-code', state: 'ready', account_family: 'claude-code' },
]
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
    ...runsOn
  }: { active?: boolean } & Partial<LimitsRunOn> = {},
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
          limitsRunOn={{ provider: null, projectAccounts: null, ...runsOn }}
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
    harnesses: HARNESSES,
    hold: null,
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
  const claudeAccount = 'default'
  it.each([
    ['Codex', 'codex', { harness: 'acp-codex' }, {}],
    ["iii with Codex's models", 'codex', {}, { provider: 'openai-codex' }],
    [
      'Claude Code',
      'claude-code',
      { harness: 'claude-code' },
      { claudeAccount },
    ],
    [
      "iii with Claude Code's models",
      'claude-code',
      {},
      { provider: 'claude-code', claudeAccount },
    ],
  ])(
    'shows the week, and opened the five hours, for %s',
    async (_, family, chat, runsOn) => {
      engine.usage = {
        'claude-code': { default: usage(1) },
        codex: { default: usage(1) },
        [family]: { default: usage(37, 85) },
      }
      await render(chat, runsOn)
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

  it('shows the Claude Code account the chat runs on', async () => {
    engine.usage = { 'claude-code': { default: usage(37), work: usage(95) } }
    await render({ harness: 'claude-code' }, { claudeAccount: 'work' })
    expect(limits()).toContain('5% left')
  })

  it.each([
    ['its own', { codex: 'second' }, null, '40% left'],
    [
      "its project's",
      undefined,
      { codex: { mode: 'pinned', account_id: 'second' } },
      '40% left',
    ],
    [
      'the default, over its project',
      { codex: 'global' },
      { codex: { mode: 'pinned', account_id: 'second' } },
      '90% left',
    ],
    ['the default', undefined, null, '90% left'],
  ])(
    'reads the Codex account of the chat: %s',
    async (_, accounts, projectAccounts, left) => {
      engine.usage = { codex: { first: usage(10), second: usage(60) } }
      engine.defaults = { codex: 'first' }
      await render(
        { harness: 'acp-codex', sessionMetadata: { accounts } },
        { projectAccounts },
      )
      expect(limits()).toContain(left)
    },
  )

  it('shows nothing until it knows the account, not even the default', async () => {
    engine.usage = {
      'claude-code': { default: usage(37), work: usage(95) },
      codex: { default: usage(37) },
    }
    await render({ harness: 'claude-code' })
    expect(section('Limits')).toBeNull()
    // Its project may pin another one.
    await render({ harness: 'acp-codex' }, { projectAccounts: undefined })
    expect(section('Limits')).toBeNull()
    // Nobody knows the provider of its next turn yet.
    await render()
    expect(section('Limits')).toBeNull()
    // Pinned to one that is gone.
    await render({
      harness: 'acp-codex',
      sessionMetadata: { accounts: { codex: 'removed' } },
    })
    expect(section('Limits')).toBeNull()
  })

  it("shows nothing for a person's own Codex, on a sign-in of its own", async () => {
    engine.usage = { codex: { default: usage(37) } }
    // The same id as the built-in one's, and no family (acp-client's README).
    engine.harnesses = [
      { id: 'acp-codex', state: 'ready', account_family: null },
    ]
    await render({ harness: 'acp-codex' })
    expect(called('harness::accounts::list')).toHaveLength(1)
    expect(section('Limits')).toBeNull()
  })

  it('has no row for an API key, nor before a first reading', async () => {
    engine.usage = { codex: { default: null } }
    await render({}, { provider: 'anthropic' })
    expect(section('Limits')).toBeNull()
    await render({ harness: 'acp-codex' })
    expect(section('Limits')).toBeNull()
  })

  it('says how old an old reading is', async () => {
    const as_of_ms = Date.now() - 40 * 60_000
    engine.usage = { codex: { default: usage(37, 10, { as_of_ms }) } }
    await render({ harness: 'acp-codex' })
    expect(limits()).toContain('read 40 min ago')
  })

  it('drops a number of a window that began again', async () => {
    const read = usage(97)
    Object.assign(read.windows[1] ?? {}, { reset_since_read: true })
    engine.usage = { codex: { default: read } }
    await render({ harness: 'acp-codex' })
    expect(limits()).toContain('This week · starts again now, not read yet')
    expect(limits()).not.toContain('3%')
  })

  it('reads nothing while its item is off or the panel is closed', async () => {
    engine.usage = { codex: { default: usage(37) } }
    await render({ harness: 'acp-codex' }, { active: false })
    window.localStorage.setItem('iii-context-shown', '[]')
    act(() => root?.unmount())
    root = null
    resetFoldedGroups()
    await render({ harness: 'acp-codex' })
    expect(called('harness::accounts::list')).toEqual([])
    expect(called('harness::status')).toEqual([])
    expect(called('state::get')).toEqual([])
    expect(engine.observed.map(({ fn }) => fn)).not.toContain(
      'harness::accounts::on-changed',
    )
  })

  it('reads again when the accounts changed', async () => {
    engine.usage = { codex: { default: usage(37) } }
    await render({ harness: 'acp-codex' })
    engine.usage = { codex: { default: usage(50) } }
    await emit('harness::accounts::on-changed', { harness: 'codex' })
    await vi.waitFor(() => expect(limits()).toContain('50% left'))
  })

  it('drops the answer of an earlier read, and of one that failed', async () => {
    const list = (left: number) => ({
      harnesses: [
        {
          id: 'codex',
          runs: RUNS.codex,
          default: 'default',
          accounts: [{ id: 'default', usage: usage(100 - left) }],
        },
      ],
    })
    const reads: {
      resolve: (answer: unknown) => void
      reject: (error: Error) => void
    }[] = []
    engine.hold = () =>
      new Promise((resolve, reject) => reads.push({ resolve, reject }))
    await render({ harness: 'acp-codex' })
    const again = async (count: number) => {
      await emit('harness::accounts::on-changed', { harness: 'codex' })
      await vi.waitFor(() => expect(reads).toHaveLength(count))
    }
    await again(2)
    await act(async () => reads[1]?.resolve(list(50)))
    expect(limits()).toContain('50% left')
    await act(async () => reads[0]?.resolve(list(63)))
    expect(limits()).toContain('50% left')
    // The accounts changed, and nobody can say how.
    await again(3)
    await act(async () => reads[2]?.reject(new Error('no answer')))
    expect(section('Limits')).toBeNull()
  })

  it('says when the chat goes on by itself, and when it only tries', async () => {
    const until_ms = Date.now() + HOUR
    engine.wait = { until_ms, provider_named: true }
    await render({ harness: 'acp-codex', status: 'error' })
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
  const agent = { estimator: 'agent', provider: 'acp-codex' }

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
    await render({ harness: 'acp-codex' })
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
