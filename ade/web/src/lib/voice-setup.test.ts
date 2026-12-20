// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const api = vi.hoisted(() => ({
  addWorkersWithProgress: vi.fn(),
  fetchOnboardingState: vi.fn(),
  installedWorkerNames: vi.fn(),
  readableError: (error: unknown) =>
    error instanceof Error ? error.message : String(error),
}))
const functions = vi.hoisted(() => ({
  awaitFunctions: vi.fn(),
  missingFunctions: vi.fn(),
}))
vi.mock('@/lib/onboarding/api', () => api)
vi.mock('@/lib/onboarding/functions', () => functions)

async function load() {
  vi.resetModules()
  const setup = await import('./voice-setup')
  const slots = await import('./ui-slots')
  /** What the voice worker's UI does once it connects. */
  const registerVoiceMic = (run = vi.fn()) => {
    slots.registerExtComposerAction({
      id: setup.VOICE_ACTION_ID,
      render: () => null,
      command: { title: 'Dictate', run },
      scope: 'voice',
      path: '/ui/voice/page.js',
    } as never)
    return run
  }
  return { setup, registerVoiceMic }
}

beforeEach(() => {
  localStorage.clear()
  functions.awaitFunctions.mockResolvedValue(undefined)
  functions.missingFunctions.mockResolvedValue([])
  api.installedWorkerNames.mockResolvedValue(new Set(['harness']))
  api.fetchOnboardingState.mockResolvedValue({ status: 'completed' })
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
  it('adds the voice worker and starts dictating once its mic registers', async () => {
    const { setup, registerVoiceMic } = await load()
    let run: ReturnType<typeof vi.fn> | undefined
    api.addWorkersWithProgress.mockImplementation(async () => {
      run = registerVoiceMic()
      return { note: 'voice running' }
    })

    await setup.installVoice({ start: true })

    expect(api.addWorkersWithProgress).toHaveBeenCalledWith(
      ['voice'],
      expect.any(Function),
    )
    expect(run).toHaveBeenCalledTimes(1)
  })

  it('does not start dictating for a background install', async () => {
    const { setup, registerVoiceMic } = await load()
    let run: ReturnType<typeof vi.fn> | undefined
    api.addWorkersWithProgress.mockImplementation(async () => {
      run = registerVoiceMic()
      return {}
    })

    await setup.installVoice()

    expect(run).not.toHaveBeenCalled()
  })

  it('joins a running install, and a click during it still starts dictation', async () => {
    const { setup, registerVoiceMic } = await load()
    let finish: () => void = () => {}
    let run: ReturnType<typeof vi.fn> | undefined
    api.addWorkersWithProgress.mockImplementation(
      () =>
        new Promise((resolve) => {
          finish = () => {
            run = registerVoiceMic()
            resolve({})
          }
        }),
    )

    const background = setup.installVoice()
    await vi.waitFor(() =>
      expect(api.addWorkersWithProgress).toHaveBeenCalled(),
    )
    const clicked = setup.installVoice({ start: true })
    finish()
    await Promise.all([background, clicked])

    expect(api.addWorkersWithProgress).toHaveBeenCalledTimes(1)
    expect(run).toHaveBeenCalledTimes(1)
  })

  it('says what failed so the mic can offer a retry', async () => {
    const { setup } = await load()
    api.addWorkersWithProgress.mockRejectedValue(new Error('compose failed'))

    await setup.installVoice({ start: true })

    expect(setup.readVoiceSetup()).toEqual({
      phase: 'failed',
      error: 'compose failed',
    })
  })
})

describe('scheduleVoiceAutoInstall', () => {
  it('adds voice once on a stack without it', async () => {
    vi.useFakeTimers()
    const { setup, registerVoiceMic } = await load()
    api.addWorkersWithProgress.mockImplementation(async () => {
      registerVoiceMic()
      return {}
    })

    setup.scheduleVoiceAutoInstall()
    await vi.advanceTimersByTimeAsync(10_000)

    expect(api.addWorkersWithProgress).toHaveBeenCalledTimes(1)
    expect(localStorage.getItem('ade.voice.auto-install')).not.toBeNull()

    // Never again from this browser, even if voice is removed later.
    const again = await load()
    again.setup.scheduleVoiceAutoInstall()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(api.addWorkersWithProgress).toHaveBeenCalledTimes(1)
  })

  it('leaves a stack that already runs voice alone', async () => {
    vi.useFakeTimers()
    const { setup } = await load()
    api.installedWorkerNames.mockResolvedValue(new Set(['voice']))

    setup.scheduleVoiceAutoInstall()
    await vi.advanceTimersByTimeAsync(10_000)

    expect(api.addWorkersWithProgress).not.toHaveBeenCalled()
  })

  it('skips a stack without compose', async () => {
    vi.useFakeTimers()
    const { setup } = await load()
    functions.missingFunctions.mockResolvedValue(['compose::add'])

    setup.scheduleVoiceAutoInstall()
    await vi.advanceTimersByTimeAsync(10_000)

    expect(api.addWorkersWithProgress).not.toHaveBeenCalled()
    expect(localStorage.getItem('ade.voice.auto-install')).toBeNull()
  })

  it('leaves an engine picked in the switcher alone', async () => {
    vi.useFakeTimers()
    localStorage.setItem(
      'iii-engines',
      JSON.stringify({
        engines: [
          { id: 'engine-b', name: 'B', url: 'ws://10.0.0.2:49134', addedAt: 1 },
        ],
      }),
    )
    sessionStorage.setItem('iii-engine-active-tab', 'engine-b')
    try {
      const { setup } = await load()
      setup.scheduleVoiceAutoInstall()
      await vi.advanceTimersByTimeAsync(10_000)
      expect(api.addWorkersWithProgress).not.toHaveBeenCalled()
    } finally {
      sessionStorage.removeItem('iii-engine-active-tab')
      localStorage.removeItem('iii-engines')
    }
  })

  it('waits for the first-run wizard to finish', async () => {
    vi.useFakeTimers()
    const { setup, registerVoiceMic } = await load()
    api.fetchOnboardingState.mockResolvedValue({ status: 'new' })
    api.addWorkersWithProgress.mockImplementation(async () => {
      registerVoiceMic()
      return {}
    })

    setup.scheduleVoiceAutoInstall()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(api.addWorkersWithProgress).not.toHaveBeenCalled()

    api.fetchOnboardingState.mockResolvedValue({ status: 'completed' })
    await vi.advanceTimersByTimeAsync(30_000)
    expect(api.addWorkersWithProgress).toHaveBeenCalledTimes(1)
  })
})
