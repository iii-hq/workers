// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const api = vi.hoisted(() => ({
  addWorkersWithProgress: vi.fn(),
  readableError: (error: unknown) =>
    error instanceof Error ? error.message : String(error),
}))
vi.mock('@/lib/onboarding/api', () => api)
vi.mock('@/lib/onboarding/functions', () => ({
  awaitFunctions: async () => {},
}))

async function load() {
  vi.resetModules()
  const setup = await import('./voice-setup')
  const slots = await import('./ui-slots')
  const registerVoiceMic = () => {
    const run = vi.fn()
    slots.registerExtComposerAction({
      id: 'voice-dictate',
      render: () => null,
      command: { title: 'Dictate', run },
      scope: 'voice',
      path: '/ui/voice/page.js',
    })
    return run
  }
  /** What Voice has there while dictation is off; `pending` until it knows. */
  const registerNoMic = (pending = false) =>
    slots.registerExtComposerAction({
      id: 'voice-dictate',
      render: () => null,
      pending,
      scope: 'voice',
      path: '/ui/voice/page.js',
    })
  return { setup, registerVoiceMic, registerNoMic }
}

beforeEach(() => {
  api.addWorkersWithProgress.mockResolvedValue({})
  vi.stubGlobal('requestAnimationFrame', (fn: () => void) => {
    fn()
    return 0
  })
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.clearAllMocks()
})

describe('installVoice', () => {
  it('shares one install and starts dictation only once for concurrent requests', async () => {
    const { setup, registerVoiceMic } = await load()
    const first = setup.installVoice()
    const second = setup.installVoice()
    const run = registerVoiceMic()
    await Promise.all([first, second])

    expect(api.addWorkersWithProgress).toHaveBeenCalledTimes(1)
    expect(run).toHaveBeenCalledTimes(1)
  })

  it('reports an install failure and starts dictation on retry', async () => {
    const { setup, registerVoiceMic } = await load()
    api.addWorkersWithProgress.mockRejectedValueOnce(
      new Error('compose failed'),
    )

    await setup.installVoice()
    expect(setup.readVoiceSetup()).toEqual({
      phase: 'failed',
      error: 'compose failed',
    })

    const retry = setup.installVoice()
    const run = registerVoiceMic()
    await retry
    expect(api.addWorkersWithProgress).toHaveBeenCalledTimes(2)
    expect(run).toHaveBeenCalledTimes(1)
    expect(setup.readVoiceSetup()).toEqual({ phase: 'idle' })
  })

  it('waits for the real microphone behind one that cannot start yet', async () => {
    const { setup, registerVoiceMic, registerNoMic } = await load()
    const remove = registerNoMic(true)
    let done = false
    const attempt = setup.installVoice().then(() => {
      done = true
    })
    await vi.waitFor(() =>
      expect(setup.readVoiceSetup()).toEqual({
        phase: 'installing',
        note: 'Loading the microphone',
      }),
    )
    // It has seen the one that is there, and waits.
    await new Promise((resolve) => setTimeout(resolve))
    expect(done).toBe(false)
    remove()
    const run = registerVoiceMic()
    await attempt
    expect(run).toHaveBeenCalledTimes(1)
  })

  it('ends without a dictation where dictation is switched off', async () => {
    const { setup, registerNoMic } = await load()
    registerNoMic()
    await setup.installVoice()
    expect(setup.readVoiceSetup()).toEqual({ phase: 'idle' })
  })

  it('does not start dictation if the microphone registers after the timeout', async () => {
    vi.useFakeTimers()
    const { setup, registerVoiceMic } = await load()
    const attempt = setup.installVoice()
    await vi.advanceTimersByTimeAsync(60_000)
    await attempt

    expect(setup.readVoiceSetup().phase).toBe('failed')
    const run = registerVoiceMic()
    await vi.runAllTimersAsync()
    expect(run).not.toHaveBeenCalled()
  })
})
