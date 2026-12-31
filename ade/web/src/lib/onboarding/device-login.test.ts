import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { DEVICE_PROVIDERS, SUBSCRIPTION_PROVIDERS } from './catalog'
import {
  cancelDeviceLogin,
  createLoginPoller,
  type DevicePoll,
  type DevicePollStatus,
  pollDeviceLogin,
  startDeviceLogin,
} from './device-login'

const call = vi.fn()

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call }),
}))

vi.mock('./api', () => ({
  installedWorkerNames: async () =>
    new Set(['provider-openai-codex', 'provider-github-copilot']),
  addWorkersWithProgress: vi.fn(),
}))

beforeEach(() => {
  vi.useFakeTimers()
})

afterEach(() => {
  vi.useRealTimers()
})

function poller(
  statuses: DevicePollStatus[] = [],
  { minIntervalMs = 0, until }: { minIntervalMs?: number; until?: number } = {},
) {
  const poll = vi.fn(
    async (): Promise<DevicePoll> => ({
      status: statuses.shift() ?? 'pending',
    }),
  )
  const results: (DevicePoll | Error)[] = []
  const handle = createLoginPoller({
    poll,
    onResult: (result) => results.push(result),
    minIntervalMs,
    until,
  })
  return { poll, results, handle }
}

describe('createLoginPoller', () => {
  it('checks 5 s after the page opens, then every 5 s, until told to stop', async () => {
    const { poll, handle } = poller()
    handle.begin()
    await vi.advanceTimersByTimeAsync(4_999)
    expect(poll).toHaveBeenCalledTimes(0)
    await vi.advanceTimersByTimeAsync(1)
    expect(poll).toHaveBeenCalledTimes(1)
    for (const total of [2, 3, 4, 5, 6, 7, 8]) {
      await vi.advanceTimersByTimeAsync(5_000)
      expect(poll).toHaveBeenCalledTimes(total)
    }
    handle.stop()
    await vi.advanceTimersByTimeAsync(600_000)
    expect(poll).toHaveBeenCalledTimes(8)
  })

  it('checks at once on a return to the tab, no sooner than the interval allows', async () => {
    const { poll, handle } = poller([], { minIntervalMs: 5_000 })
    handle.begin()
    await vi.advanceTimersByTimeAsync(5_000)
    expect(poll).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(2_000)
    handle.checkNow()
    await vi.advanceTimersByTimeAsync(2_999) // 5 s since the last check is the floor
    expect(poll).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(poll).toHaveBeenCalledTimes(2)
  })

  it('a return to the tab before the page was opened checks nothing', async () => {
    const { poll, handle } = poller()
    handle.checkNow()
    await vi.advanceTimersByTimeAsync(60_000)
    expect(poll).toHaveBeenCalledTimes(0)
  })

  it('stops on success, an expired code, a denial or a failure', async () => {
    for (const terminal of ['ok', 'expired', 'denied', 'failed'] as const) {
      const { poll, results, handle } = poller(['pending', terminal])
      handle.begin()
      await vi.advanceTimersByTimeAsync(10_000)
      expect(results.map((entry) => (entry as DevicePoll).status)).toEqual([
        'pending',
        terminal,
      ])
      handle.checkNow()
      await vi.advanceTimersByTimeAsync(200_000)
      expect(poll).toHaveBeenCalledTimes(2)
    }
  })

  it('says the code expired at its time, without asking the worker', async () => {
    const { poll, results, handle } = poller([], {
      until: Date.now() + 12_000,
    })
    handle.begin()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(poll).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(5_000)
    expect(poll).toHaveBeenCalledTimes(2)
    expect(results.at(-1)).toEqual({ status: 'expired' })
    await vi.advanceTimersByTimeAsync(60_000)
    expect(poll).toHaveBeenCalledTimes(2)
  })

  it('reports an error and tries again after 10 s', async () => {
    const results: (DevicePoll | Error)[] = []
    const poll = vi
      .fn<() => Promise<DevicePoll>>()
      .mockRejectedValueOnce(new Error('engine down'))
      .mockResolvedValue({ status: 'pending' })
    const handle = createLoginPoller({ poll, onResult: (r) => results.push(r) })
    handle.begin()
    await vi.advanceTimersByTimeAsync(5_000)
    expect(results[0]).toBeInstanceOf(Error)
    await vi.advanceTimersByTimeAsync(9_999)
    expect(poll).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(poll).toHaveBeenCalledTimes(2)
    expect(results[1]).toEqual({ status: 'pending' })
  })

  it("keeps GitHub's interval between polls and widens it on slow_down", async () => {
    const { poll, handle } = poller(['slow_down'], { minIntervalMs: 5_000 })
    handle.begin()
    await vi.advanceTimersByTimeAsync(5_000) // slow_down: gap now 10 s
    expect(poll).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(9_999)
    expect(poll).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(poll).toHaveBeenCalledTimes(2)
  })

  it('does nothing after stop', async () => {
    const { poll, handle } = poller()
    handle.begin()
    handle.stop()
    handle.checkNow()
    await vi.advanceTimersByTimeAsync(200_000)
    expect(poll).toHaveBeenCalledTimes(0)
  })
})

const codex = SUBSCRIPTION_PROVIDERS.find(
  (provider) => provider.toolId === 'codex',
)?.deviceLogin
const copilot = DEVICE_PROVIDERS[0]

describe('device login', () => {
  beforeEach(() => {
    call.mockReset()
  })

  it('follows the login id Codex hands out, until its deadline', async () => {
    if (!codex) throw new Error('Codex signs in from the ADE')
    const deadline = Math.floor(Date.now() / 1_000) + 900
    call.mockResolvedValue({
      login_id: 'login-1',
      user_code: 'ABCD-1234',
      verification_uri: 'https://auth.openai.com/codex/device',
      expires_at: deadline,
      interval: 5,
    })
    const code = await startDeviceLogin(codex, () => undefined)
    expect(call).toHaveBeenCalledWith(
      'provider::openai-codex::login::start',
      {},
    )
    expect(code).toMatchObject({
      device_code: 'login-1',
      user_code: 'ABCD-1234',
      interval: 5,
      expires_at: deadline * 1_000,
    })
  })

  it("takes GitHub's expires_in from now, and 15 minutes when nothing is said", async () => {
    call.mockResolvedValueOnce({
      device_code: 'device-1',
      user_code: 'B45D-2A43',
      verification_uri: 'https://github.com/login/device',
      expires_in: 899,
    })
    const code = await startDeviceLogin(copilot, () => undefined)
    expect(code.expires_at).toBe(Date.now() + 899_000)
    call.mockResolvedValueOnce({
      device_code: 'device-2',
      user_code: 'B45D-2A44',
      verification_uri: 'https://github.com/login/device',
    })
    const quiet = await startDeviceLogin(copilot, () => undefined)
    expect(quiet.expires_at).toBe(Date.now() + 900_000)
  })

  it('refuses a start that returns no code', async () => {
    call.mockResolvedValue({ verification_uri: 'https://github.com' })
    await expect(startDeviceLogin(copilot, () => undefined)).rejects.toThrow(
      'GitHub Copilot did not return a sign-in code.',
    )
  })

  it('polls Codex by login id, and keeps the reason of a failure', async () => {
    if (!codex) throw new Error('Codex signs in from the ADE')
    call
      .mockResolvedValueOnce({ status: 'pending' })
      .mockResolvedValueOnce({
        status: 'error',
        error: { code: 'device_login_disabled', message: 'disabled' },
      })
      .mockResolvedValueOnce({ status: 'canceled' })
      .mockResolvedValueOnce({ status: 'ok' })
    expect(await pollDeviceLogin(codex, 'login-1')).toEqual({
      status: 'pending',
    })
    expect(call).toHaveBeenLastCalledWith(
      'provider::openai-codex::login::poll',
      { login_id: 'login-1' },
    )
    expect(await pollDeviceLogin(codex, 'login-1')).toEqual({
      status: 'failed',
      code: 'device_login_disabled',
      message: 'disabled',
    })
    expect(await pollDeviceLogin(codex, 'login-1')).toEqual({
      status: 'failed',
    })
    expect(await pollDeviceLogin(codex, 'login-1')).toEqual({ status: 'ok' })
  })

  it('still polls GitHub Copilot by device code', async () => {
    call.mockResolvedValue({ status: 'slow_down' })
    expect(await pollDeviceLogin(copilot, 'device-1')).toEqual({
      status: 'slow_down',
    })
    expect(call).toHaveBeenCalledWith('provider::github-copilot::login::poll', {
      device_code: 'device-1',
    })
  })

  it('cancels on the worker where it can, and lets a GitHub code lapse', async () => {
    if (!codex) throw new Error('Codex signs in from the ADE')
    call.mockResolvedValue({ ok: true })
    await cancelDeviceLogin(codex, 'login-1')
    expect(call).toHaveBeenCalledWith('provider::openai-codex::login::cancel', {
      login_id: 'login-1',
    })
    call.mockClear()
    await cancelDeviceLogin(copilot, 'device-1')
    expect(call).not.toHaveBeenCalled()
  })
})
