/**
 * What the console asks of the engine about its functions: when it opens, when
 * they change, and when somebody opens a menu that lists them all.
 */
import { createEngineTraceSource } from '@iii-dev/traces-ui'
import { expect, it, vi } from 'vitest'
import { readProviderQuotas } from './backend/provider-quota'
import {
  getChatCapabilities,
  refreshChatCapabilities,
  startChatCapabilities,
} from './chat-capabilities'
import {
  readEngineFunctions,
  SETTLE_MS,
  whenFunctionsQuiet,
} from './engine-functions'
import { functionRegistered } from './function-presence'
import { fetchFunctionsCatalog } from './functions-catalog'
import { iiiMentionRuntime } from './mentions/runtime'
import { readEngine } from './palette/sources'

const { client, handlers, observed } = vi.hoisted(() => {
  const handlers = new Map<string, () => void>()
  const observed: { function_id: string; target: string }[] = []
  return {
    handlers,
    observed,
    client: {
      browserId: 'tab',
      call: vi.fn(async (fn: string) => {
        await new Promise((resolve) => setTimeout(resolve, 5))
        return fn === 'engine::functions::list'
          ? { functions: [{ function_id: 'harness::retry' }] }
          : {}
      }),
      on: (id: string, handler: () => void) => {
        handlers.set(`${id}::tab`, handler)
        return () => {}
      },
      observe: (
        source: { function_id: string },
        target: string,
        _options?: unknown,
        onState?: (state: string) => void,
      ) => {
        observed.push({ function_id: source.function_id, target })
        onState?.('active')
        return () => {}
      },
      addConnectionStateListener: (listener: (state: string) => void) => {
        listener('connected')
        return () => {}
      },
    },
  }
})
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => client }))

/** Reads of the whole list; one narrowed to a few functions is small. */
const wholeLists = () =>
  client.call.mock.calls.filter(([fn, payload]: unknown[]) => {
    const { prefix, search } = (payload ?? {}) as Record<string, unknown>
    return fn === 'engine::functions::list' && !prefix && !search
  }).length
const functionsChanged = () => {
  for (const { function_id, target } of observed) {
    if (function_id === 'engine::on-functions-changed') handlers.get(target)?.()
  }
}

it('opens and follows changes without the whole list', async () => {
  startChatCapabilities()
  const opening = () =>
    Promise.all([
      refreshChatCapabilities(),
      readProviderQuotas(),
      iiiMentionRuntime.listProviders(),
      functionRegistered('harness::retry'),
    ])
  await opening()
  const asked = client.call.mock.calls.length
  await opening()
  expect(client.call.mock.calls.length).toBe(asked)
  expect(getChatCapabilities().harnessRetry).toBe(true)

  functionsChanged()
  await new Promise((resolve) => setTimeout(resolve, SETTLE_MS + 100))
  // The capabilities ask again by themselves.
  expect(client.call.mock.calls.length).toBeGreaterThan(asked)
  await opening()
  expect(wholeLists()).toBe(0)
})

it('reads the whole list once for every menu, and once more after a change', async () => {
  const menus = () =>
    Promise.all([
      iiiMentionRuntime.listProviders({ all: true }),
      fetchFunctionsCatalog(),
      readEngine(),
      whenFunctionsQuiet().then(readEngineFunctions),
    ])
  await menus()
  await menus()
  expect(wholeLists()).toBe(1)
  functionsChanged()
  await menus()
  expect(wholeLists()).toBe(2)
})

it('gives the traces page the list a host already has', async () => {
  const connect = vi.fn()
  const source = createEngineTraceSource(connect, {
    listFunctions: async () => ({
      functions: [
        { function_id: 'a::hidden', metadata: { trace_hidden: true } },
        { function_id: 'a::shown' },
      ],
    }),
  })
  expect(await source.hiddenFunctionIds?.()).toEqual(new Set(['a::hidden']))
  expect(connect).not.toHaveBeenCalled()
})
