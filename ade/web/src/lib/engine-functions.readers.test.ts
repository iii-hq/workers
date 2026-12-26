/**
 * What the console asks of the engine when it opens: everything that wants
 * the whole function list, at once.
 */
import { createEngineTraceSource } from '@iii-dev/traces-ui'
import { expect, it, vi } from 'vitest'
import { readProviderQuotas } from './backend/provider-quota'
import {
  refreshChatCapabilities,
  startChatCapabilities,
} from './chat-capabilities'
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

/** Reads of the whole list; one narrowed by a prefix is small. */
const wholeLists = () =>
  client.call.mock.calls.filter(
    ([fn, payload]: unknown[]) =>
      fn === 'engine::functions::list' &&
      !(payload as { prefix?: string } | undefined)?.prefix,
  ).length

it('reads the whole list once for everybody, and once more after a change', async () => {
  const everybody = () =>
    Promise.all([
      refreshChatCapabilities(),
      readProviderQuotas(),
      iiiMentionRuntime.listProviders(),
      fetchFunctionsCatalog(),
      functionRegistered('harness::retry'),
      readEngine(),
    ])
  startChatCapabilities()
  await everybody()
  await everybody()
  expect(wholeLists()).toBe(1)

  for (const { function_id, target } of observed) {
    if (function_id === 'engine::on-functions-changed') handlers.get(target)?.()
  }
  await everybody()
  await new Promise((resolve) => setTimeout(resolve, 400))
  await everybody()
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
