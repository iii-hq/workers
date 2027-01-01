/**
 * `wrapSdk.on()` fan-out: the underlying SDK throws on a duplicate function
 * id, but two live streams legitimately bind the same constant handler id.
 * The wrapper must multiplex listeners over one SDK registration (regression:
 * a second session's send died silently while another session streamed).
 */

import type {
  CallRequest,
  InitOptions,
  ISdk,
  ObserveSource,
  RegisterFunctionOptions,
  RemoteFunctionHandler,
} from 'iii-browser-sdk'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { engineReturned, setConnectionGone } from './engine-return'
import type { SavedEngine } from './engines'
import {
  __resetIiiClientForTests,
  __setIiiClientDepsForTests,
  getIiiClient,
  type IIIConnectionState,
  wrapSdk,
} from './iii-client'

function fakeSdk() {
  const functions = new Map<string, RemoteFunctionHandler>()
  const registered: Array<RegisterFunctionOptions | undefined> = []
  const calls: CallRequest[] = []
  const observed: Array<{ source: ObserveSource; target: unknown }> = []
  const disposed: string[] = []
  const sdk = {
    registerFunction(
      id: string,
      handler: RemoteFunctionHandler,
      options?: RegisterFunctionOptions,
    ) {
      // Mirror iii-browser-sdk's duplicate guard (dist/index.mjs:291).
      if (functions.has(id))
        throw new Error(`function id already registered: ${id}`)
      functions.set(id, handler)
      registered.push(options)
      return {
        unregister: () => {
          functions.delete(id)
        },
      }
    },
    call: async (request: CallRequest) => {
      calls.push(request)
      return null
    },
    observe: (source: ObserveSource, target: unknown) => {
      const id = `obs-${observed.length + 1}`
      observed.push({ source, target })
      return {
        id,
        dispose: async () => {
          disposed.push(id)
        },
      }
    },
    addConnectionStateListener: () => () => {},
    shutdown: async () => {},
  } as unknown as ISdk
  return { sdk, functions, registered, calls, observed, disposed }
}

const BROWSER_ID = 'console-test'

function namespaceOf(request: CallRequest): string | undefined {
  return 'namespace' in request ? request.namespace : undefined
}
// What an injected UI built against an older console still passes: the
// host must translate it to capture, never forward it.
const LEGACY_DELIVER_INPUT = 'input' as const
const FN = 'iii::console::turn_completed'
const SDK_ID = `${FN}::${BROWSER_ID}`

describe('a call whose connection breaks', () => {
  /** An SDK that never answers, and whose connection the test holds. */
  function hanging() {
    const listeners: ((state: IIIConnectionState) => void)[] = []
    const sent: string[] = []
    const sdk = Object.assign(fakeSdk().sdk, {
      call: ({ function_id }: { function_id: string }) => {
        sent.push(function_id)
        return new Promise(() => {})
      },
      addConnectionStateListener: (listener: (typeof listeners)[number]) => {
        listeners.push(listener)
        listener('connected')
        return () => {}
      },
    }) as unknown as ISdk
    return {
      client: wrapSdk(sdk, BROWSER_ID),
      sent: () => sent,
      state: (s: IIIConnectionState) => {
        for (const listener of listeners) listener(s)
      },
    }
  }

  it('is given up once the page stays, as a timeout', async () => {
    const { client, state } = hanging()
    const answer = client.call('session::list')
    state('disconnected')
    state('connected')
    engineReturned()
    await expect(answer).rejects.toMatchObject({ code: 'TIMEOUT' })
    await client.dispose()
  })

  it('fails when a break it was made in turns out longer', async () => {
    const { client, state } = hanging()
    state('disconnected')
    const answer = client.call('session::delete')
    state('reconnecting')
    setConnectionGone(true)
    await expect(answer).rejects.toMatchObject({ code: 'NOT_CONNECTED' })
    setConnectionGone(false)
    await client.dispose()
  })

  it('refuses actions behind an open proxy but lets the probe through', async () => {
    const { client, state, sent } = hanging()
    state('disconnected')
    setConnectionGone(true)
    state('connected')
    const deleted = client.call('session::delete')
    client
      .call('engine::workers::list', {}, { evenIfGone: true })
      .catch(() => {})
    await expect(deleted).rejects.toMatchObject({ code: 'NOT_CONNECTED' })
    expect(sent()).toEqual(['engine::workers::list'])
    setConnectionGone(false)
    void client.call('session::list')
    expect(sent()).toEqual(['engine::workers::list', 'session::list'])
    await client.dispose()
  })

  it('is connected for its readers only once the engine is behind the socket', async () => {
    const { client, state } = hanging()
    const seen: string[] = []
    const off = client.addConnectionStateListener((s) => void seen.push(s))
    state('disconnected')
    setConnectionGone(true)
    state('connected')
    expect(seen).toEqual(['connected', 'disconnected', 'reconnecting'])
    setConnectionGone(false)
    expect(seen.at(-1)).toBe('connected')
    off()
    await client.dispose()
  })

  it('waits no longer than its own time where nobody says that it is gone', async () => {
    const { client, state } = hanging()
    state('disconnected')
    await expect(
      client.call('session::get', {}, { timeoutMs: 20 }),
    ).rejects.toMatchObject({ code: 'NOT_CONNECTED' })
    await client.dispose()
  })

  it('fails at once when it is made while the connection is gone', async () => {
    const { client, state } = hanging()
    state('disconnected')
    setConnectionGone(true)
    // The SDK would keep it, and delete the chat once it is back.
    await expect(client.call('session::delete')).rejects.toMatchObject({
      code: 'NOT_CONNECTED',
    })
    setConnectionGone(false)
    await client.dispose()
  })

  it('goes on when it was made during the break: it is sent afterwards', async () => {
    const { client, state } = hanging()
    const settled = vi.fn()
    state('disconnected')
    client.call('session::list').then(settled, settled)
    // The first try to come back fails.
    state('reconnecting')
    state('disconnected')
    state('connected')
    client.call('session::get').then(settled, settled)
    engineReturned()
    await new Promise((resolve) => setTimeout(resolve))
    expect(settled).not.toHaveBeenCalled()

    // It was sent now, so the next break loses its answer.
    state('disconnected')
    state('connected')
    engineReturned()
    await vi.waitFor(() => expect(settled).toHaveBeenCalledTimes(2))
    await client.dispose()
  })
})

describe('wrapSdk on() fan-out', () => {
  it('allows two listeners on the same function id and delivers to both', async () => {
    const { sdk, functions } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)

    const seenA: unknown[] = []
    const seenB: unknown[] = []
    client.on(FN, (p) => void seenA.push(p))
    // Before the fix this threw `function id already registered`.
    client.on(FN, (p) => void seenB.push(p))

    expect(functions.size).toBe(1)
    await functions.get(SDK_ID)?.({ session_id: 's1' })
    expect(seenA).toEqual([{ session_id: 's1' }])
    expect(seenB).toEqual([{ session_id: 's1' }])
  })

  it('detaching one listener keeps the other live; last detach releases the SDK registration', async () => {
    const { sdk, functions } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)

    const seenA: unknown[] = []
    const seenB: unknown[] = []
    const offA = client.on(FN, (p) => void seenA.push(p))
    const offB = client.on(FN, (p) => void seenB.push(p))

    offA()
    await functions.get(SDK_ID)?.({ session_id: 's2' })
    expect(seenA).toEqual([])
    expect(seenB).toEqual([{ session_id: 's2' }])

    offB()
    expect(functions.size).toBe(0)

    // A fresh subscription after full release re-registers cleanly.
    const seenC: unknown[] = []
    client.on(FN, (p) => void seenC.push(p))
    await functions.get(SDK_ID)?.({ session_id: 's3' })
    expect(seenC).toEqual([{ session_id: 's3' }])
  })

  it('one listener throwing does not starve the others', async () => {
    const { sdk, functions } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)

    const seen: unknown[] = []
    client.on(FN, () => {
      throw new Error('boom')
    })
    client.on(FN, (p) => void seen.push(p))

    await functions.get(SDK_ID)?.({ session_id: 's4' })
    expect(seen).toEqual([{ session_id: 's4' }])
  })

  it('registers a function nobody observes on a saved engine, whatever the caller asks', () => {
    const { sdk, registered } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID, {
      wsUrl: 'ws://other.test/ws',
      saved: { id: 'e1', name: 'Other', trusted: false },
    })

    client.on(FN, () => {})
    client.on('iii::console::other', () => {}, {
      description: 'd',
      observable: true,
    })

    const plain = { metadata: { internal: true }, observable: false }
    expect(registered).toEqual([plain, { ...plain, description: 'd' }])
  })

  it("leaves that to the ADE's proxy on this worker's engine", () => {
    const { sdk, registered } = fakeSdk()
    wrapSdk(sdk, BROWSER_ID).on(FN, () => {})

    expect(registered).toEqual([{ metadata: { internal: true } }])
  })
})

describe('namespaced browser connection', () => {
  afterEach(() => {
    __resetIiiClientForTests()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  it('passes the console runtime namespace to iii-browser-sdk', async () => {
    const { sdk } = fakeSdk()
    const calls: Array<{ url: string; options?: InitOptions }> = []
    __setIiiClientDepsForTests({
      resolveWsUrl: () => 'ws://console.test/ws',
      resolveNamespace: async () => 'project-a',
      makeBrowserId: () => BROWSER_ID,
      registerWorker: (url, options) => {
        calls.push({ url, options })
        return sdk
      },
    })

    await getIiiClient()

    expect(calls).toEqual([
      {
        url: 'ws://console.test/ws',
        options: {
          namespace: 'project-a',
          reconnectionConfig: { maxDelayMs: 5_000 },
        },
      },
    ])
  })

  it('says whether the person trusts the saved engine it is on', async () => {
    vi.stubGlobal('window', { location: { href: 'http://console.test/' } })
    vi.stubGlobal('document', { baseURI: 'http://console.test/' })
    const direct = {
      id: 'engine-b',
      name: 'Engine B',
      url: 'ws://127.0.0.1:1',
      addedAt: 1,
    }
    const cloud = { ...direct, cloud: { team: 't', computer: 'c' } }
    const connect = async (saved: SavedEngine) => {
      __setIiiClientDepsForTests({
        savedEngine: () => saved,
        registerWorker: () => fakeSdk().sdk,
      })
      return (await getIiiClient()).connection.saved
    }
    for (const saved of [direct, cloud]) {
      expect(await connect(saved)).toEqual({
        id: 'engine-b',
        name: 'Engine B',
        trusted: false,
      })
      expect((await connect({ ...saved, trusted: true }))?.trusted).toBe(true)
    }
  })

  it('uses the namespace returned by the runtime endpoint', async () => {
    const { sdk } = fakeSdk()
    const calls: Array<{ options?: InitOptions }> = []
    vi.stubGlobal('window', {
      location: { href: 'http://console.test/#/chat' },
    })
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => ({
        ok: true,
        json: async () => ({ namespace: 'project-a' }),
      })),
    )
    __setIiiClientDepsForTests({
      resolveWsUrl: () => 'ws://console.test/ws',
      makeBrowserId: () => BROWSER_ID,
      registerWorker: (_url, options) => {
        calls.push({ options })
        return sdk
      },
    })

    await getIiiClient()

    expect(calls).toEqual([
      {
        options: {
          namespace: 'project-a',
          reconnectionConfig: { maxDelayMs: 5_000 },
        },
      },
    ])
  })

  it('inherits project calls and routes engine control-plane calls to default', async () => {
    const { sdk, calls } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)

    await client.call('router::models::list', {})
    await client.call('engine::functions::list', {})
    await client.call('configuration::get', {})
    await client.call('worker::list', {})
    await client.call('sandbox::catalog::list', {})
    await client.call('sandbox-code-runner::run', {})

    expect(
      calls.map((request) =>
        'namespace' in request ? request.namespace : undefined,
      ),
    ).toEqual([
      undefined,
      'default',
      'default',
      'default',
      'default',
      undefined,
    ])
  })

  it("routes compose::* to the Compose daemon's namespace", async () => {
    const { sdk, calls, observed } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID, {
      wsUrl: 'ws://console.test/ws',
      namespace: 'default',
      composeNamespace: 'my-project',
    })

    await client.call('compose::add', { workers: ['provider-anthropic'] })
    await client.call('compose::list', {}, { namespace: 'other' })
    await client.call('router::models::list', {})
    client.observe(
      { function_id: 'compose::on-operation-progress' },
      `${FN}::${BROWSER_ID}`,
    )

    expect(calls.map(namespaceOf)).toEqual(['my-project', 'other', undefined])
    expect(observed[0]?.source.namespace).toBe('my-project')
  })

  it("sends compose::add and compose::remove to the ADE's own compose file", async () => {
    const { sdk, calls } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID, {
      wsUrl: 'ws://console.test/ws',
      composeFile: '/home/me/project/worker-compose.yaml',
    })

    await client.call('compose::add', { workers: ['provider-openai'] })
    await client.call('compose::remove', { file: '/elsewhere.yaml' })
    await client.call('compose::list', {})

    expect(calls.map((request) => request.payload)).toEqual([
      {
        file: '/home/me/project/worker-compose.yaml',
        workers: ['provider-openai'],
      },
      { file: '/elsewhere.yaml' },
      {},
    ])
  })

  it('follows the namespace the engine names when compose::* misses', async () => {
    const { sdk, observed } = fakeSdk()
    const sent: Array<string | undefined> = []
    sdk.call = (async (request: CallRequest) => {
      sent.push(namespaceOf(request))
      if (namespaceOf(request) === undefined) {
        throw {
          code: 'function_not_found',
          message:
            'Function compose::add not found in namespace default. It is registered in namespace(s): my-project.',
        }
      }
      return { operation_id: 'op-1' }
    }) as ISdk['call']
    const client = wrapSdk(sdk, BROWSER_ID)

    await expect(client.call('compose::add', {})).resolves.toEqual({
      operation_id: 'op-1',
    })
    // Remembered: the next compose call and observer go there first.
    await client.call('compose::operation', {})
    client.observe('compose::on-operation-progress', `${FN}::${BROWSER_ID}`)

    expect(sent).toEqual([undefined, 'my-project', 'my-project'])
    expect(observed[0]?.source.namespace).toBe('my-project')
  })

  it('rethrows a compose miss the engine cannot place', async () => {
    const { sdk } = fakeSdk()
    const missing = {
      code: 'function_not_found',
      message: 'Function compose::add not found in namespace default.',
    }
    let attempts = 0
    sdk.call = (async () => {
      attempts += 1
      throw missing
    }) as ISdk['call']
    const client = wrapSdk(sdk, BROWSER_ID)

    await expect(client.call('compose::add', {})).rejects.toBe(missing)
    expect(attempts).toBe(1)
  })

  it('reads the Compose namespace from the runtime endpoint', async () => {
    const { sdk } = fakeSdk()
    vi.stubGlobal('window', {
      location: { href: 'http://console.test/#/chat' },
    })
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => ({
        ok: true,
        json: async () => ({
          namespace: null,
          compose_namespace: 'alpha',
          compose_file: '/b/worker-compose.yaml',
        }),
      })),
    )
    __setIiiClientDepsForTests({
      resolveWsUrl: () => 'ws://console.test/ws',
      makeBrowserId: () => BROWSER_ID,
      registerWorker: () => sdk,
    })

    const client = await getIiiClient()

    expect(client.connection.composeNamespace).toBe('alpha')
    expect(client.connection.composeFile).toBe('/b/worker-compose.yaml')
  })

  it('observes with capture, never deliver, and resolves engine sources in default', () => {
    const { sdk, observed } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)

    client.observe('session::on-created', `${FN}::${BROWSER_ID}`)
    client.observe(
      // An injected UI built against an older console still passes deliver.
      { function_id: 'observability::on-span', deliver: LEGACY_DELIVER_INPUT },
      `${FN}::${BROWSER_ID}`,
    )
    client.observe(
      {
        function_id: 'harness::on-turn-completed',
        filters: { 'input.session_id': { $eq: 's1' } },
      },
      `${FN}::${BROWSER_ID}`,
    )
    client.observe(
      { function_id: 'payments::charge', capture: ['input', 'error'] },
      `${FN}::${BROWSER_ID}`,
    )

    expect(observed.map(({ source }) => source)).toEqual([
      { function_id: 'session::on-created', capture: ['output'] },
      {
        function_id: 'observability::on-span',
        capture: ['input'],
        namespace: 'default',
      },
      {
        function_id: 'harness::on-turn-completed',
        filters: { 'input.session_id': { $eq: 's1' } },
        capture: ['output'],
      },
      { function_id: 'payments::charge', capture: ['input', 'error'] },
    ])
    expect(observed.some(({ source }) => 'deliver' in source)).toBe(false)
    expect(observed.every(({ target }) => target === SDK_ID)).toBe(true)
  })

  function envelope(observerId: string, fields: Record<string, unknown>) {
    return {
      observer_id: observerId,
      activation_id: `act-${observerId}`,
      function_id: 'session::on-created',
      invocation_id: 'inv-1',
      status: 'success',
      started_at_ms: 1,
      duration_ms: 2,
      ...fields,
    }
  }

  it('hands a default observer the observed output, as it always did', async () => {
    const { sdk, functions } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)
    const seen: unknown[] = []
    client.on(FN, (p) => void seen.push(p))
    client.observe('session::on-created', SDK_ID)

    await functions.get(SDK_ID)?.(
      envelope('obs-1', { output: { session_id: 's1' } }),
    )
    expect(seen).toEqual([{ session_id: 's1' }])
  })

  it('hands a legacy deliver-input observer the observed input', async () => {
    const { sdk, functions } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)
    const seen: unknown[] = []
    client.on(FN, (p) => void seen.push(p))
    client.observe(
      { function_id: 'observability::on-span', deliver: LEGACY_DELIVER_INPUT },
      SDK_ID,
    )

    await functions.get(SDK_ID)?.(envelope('obs-1', { input: { span: 1 } }))
    expect(seen).toEqual([{ span: 1 }])
  })

  it('hands an observer that names its capture the whole envelope', async () => {
    const { sdk, functions } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)
    const seen: unknown[] = []
    client.on(FN, (p) => void seen.push(p))
    client.observe(
      { function_id: 'payments::charge', capture: ['input'] },
      SDK_ID,
    )

    const event = envelope('obs-1', { input: { amount: 3 } })
    await functions.get(SDK_ID)?.(event)
    expect(seen).toEqual([event])
  })

  it('projects per observer when observers share one target', async () => {
    const { sdk, functions } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)
    const seen: unknown[] = []
    client.on(FN, (p) => void seen.push(p))
    client.observe('session::on-created', SDK_ID)
    client.observe(
      { function_id: 'payments::charge', capture: ['input'] },
      SDK_ID,
    )

    const raw = envelope('obs-2', { input: { amount: 3 } })
    await functions.get(SDK_ID)?.(envelope('obs-1', { output: 'o' }))
    await functions.get(SDK_ID)?.(raw)
    expect(seen).toEqual(['o', raw])
  })

  it('an output observer whose call carried no output receives null', async () => {
    const { sdk, functions } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)
    const seen: unknown[] = []
    client.on(FN, (p) => void seen.push(p))
    client.observe('session::on-created', SDK_ID)

    await functions.get(SDK_ID)?.(envelope('obs-1', { status: 'error' }))
    expect(seen).toEqual([null])
  })

  it('passes a payload that is not an envelope of its observers through', async () => {
    const { sdk, functions } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)
    const seen: unknown[] = []
    client.on(FN, (p) => void seen.push(p))
    client.observe('session::on-created', SDK_ID)

    await functions.get(SDK_ID)?.({ session_id: 'direct' })
    const foreign = envelope('obs-other', { output: 'x' })
    await functions.get(SDK_ID)?.(foreign)
    expect(seen).toEqual([{ session_id: 'direct' }, foreign])
  })

  it('disposes every observer on dispose, once', async () => {
    const { sdk, disposed } = fakeSdk()
    const client = wrapSdk(sdk, BROWSER_ID)

    const off = client.observe('engine::on-workers-changed', SDK_ID)
    client.observe('engine::on-functions-changed', SDK_ID)
    off()
    off()
    await client.dispose()

    expect(disposed).toEqual(['obs-1', 'obs-2'])
  })

  it('refuses to connect when runtime namespace discovery fails', async () => {
    const { sdk } = fakeSdk()
    const calls: Array<{ options?: InitOptions }> = []
    vi.stubGlobal('window', { location: { href: 'http://console.test/' } })
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => ({ ok: false, status: 503 })),
    )
    __setIiiClientDepsForTests({
      resolveWsUrl: () => 'ws://console.test/ws',
      makeBrowserId: () => BROWSER_ID,
      registerWorker: (_url, options) => {
        calls.push({ options })
        return sdk
      },
    })

    await expect(getIiiClient()).rejects.toThrow(
      'Runtime namespace request failed with HTTP 503; refusing to connect to default',
    )

    expect(calls).toEqual([])
  })

  it('retries bootstrap after runtime namespace discovery recovers', async () => {
    const { sdk } = fakeSdk()
    const calls: Array<{ options?: InitOptions }> = []
    let namespaceAttempts = 0
    __setIiiClientDepsForTests({
      resolveWsUrl: () => 'ws://console.test/ws',
      resolveNamespace: async () => {
        namespaceAttempts += 1
        if (namespaceAttempts === 1) throw new Error('runtime unavailable')
        return 'project-a'
      },
      makeBrowserId: () => BROWSER_ID,
      registerWorker: (_url, options) => {
        calls.push({ options })
        return sdk
      },
    })

    await expect(getIiiClient()).rejects.toThrow('runtime unavailable')
    await getIiiClient()

    expect(namespaceAttempts).toBe(2)
    expect(calls).toEqual([
      {
        options: {
          namespace: 'project-a',
          reconnectionConfig: { maxDelayMs: 5_000 },
        },
      },
    ])
  })
})
