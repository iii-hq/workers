// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ChatSettings } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { engineReturned } from '@/lib/engine-return'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

// The engine: each `harness::chat-settings::set` waits until the test
// settles it; `get` answers `engine.server` when set. The on-changed handler
// is kept, to deliver a change made on another device.
interface Pending {
  patch: unknown
  resolve: (value: unknown) => void
  reject: (reason: unknown) => void
}
const engine = vi.hoisted(() => ({
  sets: [] as Pending[],
  gets: 0,
  server: null as unknown,
  onChanged: [] as ((payload: unknown) => void)[],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: (fn: string, payload?: unknown) => {
      if (fn === 'harness::chat-settings::set') {
        return new Promise((resolve, reject) => {
          engine.sets.push({
            patch: (payload as { patch: unknown }).patch,
            resolve,
            reject,
          })
        })
      }
      if (fn === 'harness::chat-settings::get') {
        engine.gets++
        return engine.server
          ? Promise.resolve(engine.server)
          : Promise.reject(new Error('no engine in tests'))
      }
      return Promise.reject(new Error('no engine in tests'))
    },
    on: (_id: string, handler: (payload: unknown) => void) => {
      engine.onChanged.push(handler)
      return () => {}
    },
    observe: () => () => {},
  }),
}))

import {
  type ChatSettingsApi,
  resetChatSettingsForTests,
  seedChatSettingsForTests,
  useChatSettings,
} from './use-chat-settings'

let api!: ChatSettingsApi
function Probe() {
  api = useChatSettings(true)
  return null
}

let root: Root | null = null
let host: HTMLElement | null = null

function settings(
  skip: boolean,
  autocompact: Record<string, unknown> = { mode: 'off' },
): ChatSettings {
  return {
    descriptions: { agent_writes: true },
    autocompact,
    claude_code: { skip_permissions: skip },
  }
}

async function flush() {
  await act(async () => {
    for (let i = 0; i < 10; i++) await Promise.resolve()
  })
}

beforeEach(async () => {
  engine.sets.length = 0
  engine.gets = 0
  engine.server = null
  engine.onChanged.length = 0
  setChatCapabilitiesForTests({ chatSettings: true })
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  act(() => root?.render(<Probe />))
  await flush()
  // The store's first read failed: the seed stands.
  act(() => seedChatSettingsForTests(settings(false)))
})

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  setChatCapabilitiesForTests(null)
  resetChatSettingsForTests()
})

describe('setSkipPermissions (claude-code-skip-permissions §1)', () => {
  it('shows the change at once, then the harness answer', async () => {
    let done = false
    act(() => {
      void api.setSkipPermissions(true).then(() => {
        done = true
      })
    })
    expect(api.claudeCode).toEqual({ skipPermissions: true })
    await flush()
    expect(engine.sets.map((s) => s.patch)).toEqual([
      { claude_code: { skip_permissions: true } },
    ])
    engine.sets[0]?.resolve({ settings: settings(true) })
    await flush()
    expect(done).toBe(true)
    expect(api.claudeCode).toEqual({ skipPermissions: true })
  })

  it('rolls back only the switch, keeping what another device changed meanwhile', async () => {
    let refused: unknown = null
    act(() => {
      void api.setSkipPermissions(true).catch((err: unknown) => {
        refused = err
      })
    })
    await flush()
    expect(engine.sets).toHaveLength(1)
    // Another device sets auto-compact while the change is on its way.
    act(() =>
      engine.onChanged[0]?.({
        settings: settings(false, { mode: 'tokens', tokens: 400_000 }),
      }),
    )
    act(() => {
      engine.sets[0]?.reject(new Error('refused'))
    })
    await flush()
    expect(refused).toBeInstanceOf(Error)
    expect(api.claudeCode).toEqual({ skipPermissions: false })
    expect(api.settings?.autocompact).toEqual({
      mode: 'tokens',
      tokens: 400_000,
    })
    // And the harness is read again to settle it.
    expect(engine.gets).toBeGreaterThan(0)
  })

  it('takes what the harness holds after a refusal, when it answers', async () => {
    act(() => {
      void api.setSkipPermissions(true).catch(() => {})
    })
    await flush()
    expect(engine.sets).toHaveLength(1)
    engine.server = { settings: settings(true) }
    act(() => {
      engine.sets[0]?.reject(new Error('timed out'))
    })
    await flush()
    // The write had landed after all: the harness says on.
    expect(api.claudeCode).toEqual({ skipPermissions: true })
  })

  it('lets only the latest change write: an earlier answer that comes last is ignored', async () => {
    act(() => {
      void api.setSkipPermissions(true)
      void api.setSkipPermissions(false)
    })
    expect(api.claudeCode).toEqual({ skipPermissions: false })
    await flush()
    expect(engine.sets).toHaveLength(2)
    // The latest (off) answers first, then the earlier (on).
    engine.sets[1]?.resolve({ settings: settings(false) })
    await flush()
    engine.sets[0]?.resolve({ settings: settings(true) })
    await flush()
    expect(api.claudeCode).toEqual({ skipPermissions: false })
  })

  it('lets only the latest change roll back: an earlier refusal changes nothing', async () => {
    let earlier: unknown = null
    act(() => {
      void api.setSkipPermissions(true).catch((err: unknown) => {
        earlier = err
      })
      void api.setSkipPermissions(false)
    })
    await flush()
    expect(engine.sets).toHaveLength(2)
    engine.sets[1]?.resolve({ settings: settings(false) })
    await flush()
    act(() => {
      engine.sets[0]?.reject(new Error('refused'))
    })
    await flush()
    // Still thrown to its caller, but the value stays the latest one.
    expect(earlier).toBeInstanceOf(Error)
    expect(api.claudeCode).toEqual({ skipPermissions: false })
    expect(engine.gets).toBe(1)
  })
})

it('keeps a change that comes in while it reads again after a break', async () => {
  let answer: (value: unknown) => void = () => {}
  engine.server = new Promise((resolve) => (answer = resolve))
  const before = engine.gets
  act(() => engineReturned())
  await flush()
  expect(engine.gets).toBeGreaterThan(before)
  engine.server = { settings: settings(true) }
  act(() => engine.onChanged.at(-1)?.({ settings: settings(true) }))
  expect(api.claudeCode).toEqual({ skipPermissions: true })
  answer({ settings: settings(false) })
  await flush()
  expect(api.claudeCode).toEqual({ skipPermissions: true })
})

it('shows what the harness holds when the answer to a change was lost', async () => {
  const on = { mode: 'tokens' as const, tokens: 400_000 }
  act(() => void api.setAutocompact(on).catch(() => {}))
  await flush()
  // It was stored, and the break took its answer: the change is taken back
  // while the settings are read.
  engine.server = { settings: settings(false, on) }
  act(() => engineReturned())
  act(() => engine.sets.at(-1)?.reject(new Error('lost')))
  await flush()
  expect(api.settings?.autocompact).toEqual(on)
})
