import { beforeEach, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  changes: vi.fn<() => Promise<void> | null>(() => null),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/components/chat/agent-options/use-agent-options', () => ({
  optionChanges: mocks.changes,
}))

import type { Conversation } from '@/types/chat'
import { copyAgentOptions } from './copy-agent-options'

const chat = (id: string, model = 'acp-made::big') =>
  ({ id, harness: 'acp-made', model }) as Conversation
const option = (id: string, value: string, permission = false) => ({
  id,
  type: 'select',
  value,
  values: [],
  permission,
})
const stored = (over: object = {}) => ({
  rev: 3,
  chosen: true,
  asks: true,
  options: [option('mode', 'read-only', true), option('fast-mode', 'on')],
  ...over,
})
const sets = () =>
  mocks.call.mock.calls
    .filter(([fn]) => fn === 'acp-made::harness::options::set')
    .map(([, { session_id, id, value }]) => [session_id, id, value])

beforeEach(() => {
  mocks.changes.mockReset().mockReturnValue(null)
  mocks.call.mockReset().mockResolvedValue(stored())
})

it('gives every chat the mode, and the model’s options to the same model only', async () => {
  await copyAgentOptions(chat('c'), [chat('c-1'), chat('c-2', 'acp-made::s')])
  expect(sets().sort()).toEqual([
    ['c-1', 'fast-mode', 'on'],
    ['c-1', 'mode', 'read-only'],
    ['c-2', 'mode', 'read-only'],
  ])
})

it('sets nothing where the person chose nothing', async () => {
  mocks.call.mockResolvedValue(stored({ chosen: false, asks: false }))
  await copyAgentOptions(chat('c'), [chat('c-1')])
  expect(sets()).toEqual([])
})

it('rejects when a mode can’t be read or set, or a change was refused', async () => {
  const copy = () => copyAgentOptions(chat('c'), [chat('c-1')])
  mocks.call.mockResolvedValue(stored({ options: [] }))
  await expect(copy()).rejects.toThrow('mode could not be read')
  mocks.call.mockImplementation(async (fn: string) => {
    if (fn.endsWith('::set')) throw new Error('no such mode')
    return stored()
  })
  await expect(copy()).rejects.toThrow('no such mode')
  mocks.changes.mockReturnValue(Promise.reject(new Error('refused')))
  await expect(copy()).rejects.toThrow('refused')
})

it('names each chat’s model and waits for no agent longer than ten seconds', async () => {
  await copyAgentOptions(chat('c'), [chat('c-2', 'acp-made::small')])
  expect(
    mocks.call.mock.calls.map(([, input, options]) => [input.model, options]),
  ).toEqual([
    ['big', { timeoutMs: 10_000 }],
    ['small', { timeoutMs: 10_000 }],
  ])
})
