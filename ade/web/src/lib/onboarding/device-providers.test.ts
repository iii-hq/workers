import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  deviceProviderFor,
  deviceProvidersFrom,
  discoverDeviceProviders,
} from './device-providers'

const call = vi.fn()

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call }),
}))

const REGISTRY = [
  'provider::openai-codex::login::start',
  'provider::openai-codex::login::poll',
  'provider::openai-codex::login::cancel',
  'provider::openai-codex::auth::status',
  'provider::github-copilot::login::start',
  'provider::github-copilot::login::poll',
  'provider::acme::login::start',
  'provider::acme::login::poll',
  // A start without a poll is not a device flow.
  'provider::half::login::start',
  'provider::anthropic::stream',
]

describe('deviceProvidersFrom', () => {
  it('reads every provider with login::start and login::poll, cancel where it has one', () => {
    const found = deviceProvidersFrom(REGISTRY, new Map([['acme', 'Acme AI']]))
    expect(found.map((entry) => entry.providerId)).toEqual([
      'acme',
      'github-copilot',
      'openai-codex',
    ])
    const codex = found.find((entry) => entry.providerId === 'openai-codex')
    expect(codex).toMatchObject({
      site: 'ChatGPT',
      plan: 'your ChatGPT plan',
      handle: 'login_id',
      loginCancel: 'provider::openai-codex::login::cancel',
    })
    const copilot = found.find((entry) => entry.providerId === 'github-copilot')
    expect(copilot).toMatchObject({ site: 'GitHub', loginCancel: undefined })
    const acme = found.find((entry) => entry.providerId === 'acme')
    expect(acme).toEqual({
      providerId: 'acme',
      worker: 'provider-acme',
      title: 'Acme AI',
      plan: 'your Acme AI account',
      site: 'Acme AI',
      loginStart: 'provider::acme::login::start',
      loginPoll: 'provider::acme::login::poll',
      loginCancel: undefined,
      handle: 'device_code',
    })
  })
})

describe('discoverDeviceProviders', () => {
  beforeEach(() => call.mockReset())

  it('asks the registry for provider functions, internal ones included', async () => {
    call.mockResolvedValue({
      functions: REGISTRY.map((function_id) => ({ function_id })),
    })
    const found = await discoverDeviceProviders()
    expect(call).toHaveBeenCalledWith(
      'engine::functions::list',
      { prefix: 'provider::', include_internal: true },
      { timeoutMs: 10_000 },
    )
    expect(found.map((entry) => entry.providerId)).toEqual([
      'acme',
      'github-copilot',
      'openai-codex',
    ])
  })

  it('knows none on an engine that cannot list, or lists nothing', async () => {
    call.mockRejectedValueOnce({ code: 'function_not_found' })
    expect(await discoverDeviceProviders()).toEqual([])
    call.mockResolvedValueOnce({})
    expect(await discoverDeviceProviders()).toEqual([])
  })
})

describe('deviceProviderFor', () => {
  const live = deviceProvidersFrom(REGISTRY)

  it('takes what the registry confirms for a running worker', () => {
    expect(deviceProviderFor('openai-codex', true, live)?.loginCancel).toBe(
      'provider::openai-codex::login::cancel',
    )
    expect(deviceProviderFor('acme', true, live)?.providerId).toBe('acme')
  })

  it('offers an installed worker nothing the registry does not list', () => {
    expect(deviceProviderFor('openai-codex', true, [])).toBeUndefined()
    expect(deviceProviderFor('claude-code', true, live)).toBeUndefined()
  })

  it('promises the catalog entry for a worker that is not running yet', () => {
    expect(deviceProviderFor('openai-codex', false, [])?.loginStart).toBe(
      'provider::openai-codex::login::start',
    )
    expect(deviceProviderFor('claude-code', false, [])).toBeUndefined()
  })
})
