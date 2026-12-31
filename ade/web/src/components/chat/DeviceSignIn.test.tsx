// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  DEVICE_PROVIDERS,
  type DeviceProvider,
  SUBSCRIPTION_PROVIDERS,
} from '@/lib/onboarding/catalog'
import type { DevicePoll } from '@/lib/onboarding/device-login'
import { DeviceSignIn } from './DeviceSignIn'
import { ProviderSignIn } from './ProviderSignIn'

const copyText = vi.fn(async (_text: string) => true)
vi.mock('@/lib/clipboard', () => ({
  copyTextToClipboard: (text: string) => copyText(text),
}))

const engine = vi.hoisted(() => ({
  start: vi.fn(),
  poll: vi.fn(),
  cancel: vi.fn(),
  discovered: [] as unknown[],
  scan: [] as unknown[],
}))
vi.mock('@/lib/onboarding/device-login', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/onboarding/device-login')>()),
  startDeviceLogin: (...args: unknown[]) => engine.start(...args),
  pollDeviceLogin: (...args: unknown[]) => engine.poll(...args),
  cancelDeviceLogin: (...args: unknown[]) => engine.cancel(...args),
}))
vi.mock('@/lib/onboarding/device-providers', async (importOriginal) => ({
  ...(await importOriginal<
    typeof import('@/lib/onboarding/device-providers')
  >()),
  discoverDeviceProviders: async () => engine.discovered,
}))
vi.mock('@/lib/onboarding/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/onboarding/api')>()),
  scanMachine: async () => engine.scan,
}))

const copilot = DEVICE_PROVIDERS[0]
const codex = SUBSCRIPTION_PROVIDERS.find(
  (provider) => provider.toolId === 'codex',
)?.deviceLogin as DeviceProvider

const CODE = 'B45D-2A43'
const LIFETIME_MS = 900_000
/** A code that lands `expiresIn` ms from now. */
function fresh(expiresIn = LIFETIME_MS) {
  return {
    device_code: 'device-1',
    user_code: CODE,
    verification_uri: 'https://github.com/login/device',
    expires_at: Date.now() + expiresIn,
    interval: 5,
  }
}

let container: HTMLDivElement
let root: Root
let serial = 0
const open = vi.fn()

beforeEach(() => {
  ;(
    globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
  ).IS_REACT_ACT_ENVIRONMENT = true
  vi.useFakeTimers()
  vi.setSystemTime(1_800_000_000_000)
  vi.stubGlobal('open', open)
  open.mockClear()
  copyText.mockClear()
  copyText.mockResolvedValue(true)
  engine.start.mockReset().mockImplementation(async () => fresh())
  engine.poll.mockReset().mockResolvedValue({ status: 'pending' })
  engine.cancel.mockReset().mockResolvedValue(undefined)
  engine.discovered = []
  engine.scan = []
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

/** Each test gets its own provider id: a code is kept per provider. */
function own(provider: DeviceProvider): DeviceProvider {
  serial += 1
  return { ...provider, providerId: `${provider.providerId}-${serial}` }
}

const button = (label: RegExp) => {
  const found = [...container.querySelectorAll('button')].find((entry) =>
    label.test(entry.textContent ?? ''),
  )
  if (!found) throw new Error(`no button ${label}`)
  return found
}
const codeButton = () => {
  const found = container.querySelector<HTMLButtonElement>(
    `button[aria-label*="${CODE}"]`,
  )
  if (!found) throw new Error('no code button')
  return found
}
const phase = () =>
  container.querySelector('section')?.getAttribute('data-phase')
const tick = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })

async function render(
  provider: DeviceProvider,
  props: Partial<Parameters<typeof DeviceSignIn>[0]> = {},
) {
  await act(async () =>
    root.render(<DeviceSignIn provider={provider} {...props} />),
  )
}

describe('DeviceSignIn', () => {
  it('fetches a code when the worker runs, copies it once and counts down', async () => {
    await render(own(copilot))
    expect(phase()).toBe('code')
    expect(container.textContent).toContain(CODE)
    expect(copyText).toHaveBeenCalledTimes(1)
    expect(copyText).toHaveBeenCalledWith(CODE)
    expect(container.textContent).toContain(
      'Code copied. Open GitHub and paste it.',
    )
    expect(container.textContent).toContain('Expires in 15:00')
    expect(container.textContent).toContain('github.com/login/device')
    await tick(61_000)
    expect(container.textContent).toContain('Expires in 13:59')
    // Nothing is asked of the worker before the page is opened.
    expect(engine.poll).not.toHaveBeenCalled()
  })

  it('says so when the browser refused the automatic copy, and copies by hand', async () => {
    copyText.mockResolvedValueOnce(false)
    await render(own(copilot))
    expect(container.textContent).toContain(
      'Copy the code, then open GitHub and paste it.',
    )
    expect(codeButton().textContent).toContain('Copy code')
    await act(async () => codeButton().click())
    expect(copyText).toHaveBeenCalledTimes(2)
    expect(codeButton().textContent).toContain('Copied')
    expect(codeButton().getAttribute('aria-label')).toBe(`Code ${CODE} copied`)
    expect(container.querySelector('.sr-only')?.textContent).toBe(
      'Code copied to the clipboard.',
    )
    await tick(2_000)
    expect(codeButton().textContent).toContain('Copy code')
  })

  it('a copy by hand that fails never says Copied', async () => {
    await render(own(copilot))
    copyText.mockResolvedValueOnce(false)
    await act(async () => codeButton().click())
    expect(codeButton().textContent).toContain('Copy code')
    expect(container.textContent).toContain('Copy the code, then open GitHub')
  })

  it('opens the page, waits for approval, and connects when the sign-in lands', async () => {
    const onConnected = vi.fn()
    await render(own(copilot), { onConnected })
    await act(async () => button(/^Open GitHub/).click())
    expect(open).toHaveBeenCalledWith(
      'https://github.com/login/device',
      '_blank',
      'noopener',
    )
    expect(phase()).toBe('waiting')
    expect(container.textContent).toContain(
      'Waiting for approval in your browser',
    )
    await tick(5_000)
    expect(engine.poll).toHaveBeenCalledTimes(1)
    engine.poll.mockResolvedValue({ status: 'ok' } satisfies DevicePoll)
    await tick(5_000)
    expect(phase()).toBe('connected')
    expect(container.textContent).toContain('Signed in')
    expect(onConnected).toHaveBeenCalledTimes(1)
    await tick(60_000)
    expect(engine.poll).toHaveBeenCalledTimes(2)
  })

  it('a return to the tab starts watching a code that was only shown', async () => {
    await render(own(copilot))
    await act(async () => {
      window.dispatchEvent(new Event('focus'))
    })
    expect(phase()).toBe('waiting')
    await tick(5_000)
    expect(engine.poll).toHaveBeenCalledTimes(1)
  })

  it('an expired code offers a new one, and the new one is copied again', async () => {
    engine.start.mockImplementationOnce(async () => fresh(10_000))
    await render(own(copilot))
    expect(container.textContent).toContain('Expires in 0:10')
    await tick(10_000)
    expect(phase()).toBe('expired')
    expect(container.textContent).toContain('The code expired.')
    expect(container.textContent).not.toContain(CODE)
    await act(async () => button(/Get a new code/).click())
    expect(engine.start).toHaveBeenCalledTimes(2)
    expect(phase()).toBe('code')
    expect(copyText).toHaveBeenCalledTimes(2)
  })

  it('a code the worker says expired while waiting offers a new one', async () => {
    await render(own(copilot))
    await act(async () => button(/^Open GitHub/).click())
    engine.poll.mockResolvedValue({ status: 'expired' } satisfies DevicePoll)
    await tick(5_000)
    expect(phase()).toBe('expired')
    expect(button(/Get a new code/)).toBeDefined()
  })

  it('a denied sign-in says so and offers to try again', async () => {
    await render(own(copilot))
    await act(async () => button(/^Open GitHub/).click())
    engine.poll.mockResolvedValue({ status: 'denied' } satisfies DevicePoll)
    await tick(5_000)
    expect(phase()).toBe('stopped')
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      'GitHub denied the sign-in. Try again for a new code.',
    )
    await act(async () => button(/Try again/).click())
    expect(engine.start).toHaveBeenCalledTimes(2)
  })

  it('names the fix when ChatGPT refuses device sign-in for the account', async () => {
    engine.start.mockRejectedValueOnce({
      code: 'provider/device_login_disabled',
      message: 'device login disabled',
    })
    await render(own(codex))
    expect(phase()).toBe('stopped')
    expect(container.textContent).toContain(
      'Could not start the ChatGPT sign-in.',
    )
    expect(button(/Try again/)).toBeDefined()

    engine.start.mockImplementationOnce(async () => fresh())
    await act(async () => button(/Try again/).click())
    await act(async () => button(/^Open ChatGPT/).click())
    engine.poll.mockResolvedValue({
      status: 'failed',
      code: 'device_login_disabled',
      message: 'disabled',
    } satisfies DevicePoll)
    await tick(5_000)
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      'Turn on device code login in the ChatGPT security settings',
    )
  })

  it('keeps waiting through a check that could not reach the worker', async () => {
    await render(own(copilot))
    await act(async () => button(/^Open GitHub/).click())
    engine.poll.mockRejectedValueOnce(new Error('engine away'))
    await tick(5_000)
    expect(phase()).toBe('waiting')
    expect(container.textContent).toContain('Could not check the sign-in.')
    engine.poll.mockResolvedValue({ status: 'pending' })
    await tick(10_000)
    expect(container.textContent).toContain(
      'Waiting for approval in your browser',
    )
  })

  it('cancel ends the sign-in on the worker and stops asking', async () => {
    const onCancelled = vi.fn()
    await render(own(codex), { onCancelled })
    await act(async () => button(/^Open ChatGPT/).click())
    await act(async () => button(/Cancel sign-in/).click())
    expect(engine.cancel).toHaveBeenCalledWith(
      expect.objectContaining({ loginCancel: codex.loginCancel }),
      'device-1',
    )
    expect(onCancelled).toHaveBeenCalledTimes(1)
    expect(phase()).toBe('idle')
    expect(container.textContent).not.toContain(CODE)
    expect(button(/Sign in with ChatGPT/)).toBeDefined()
    await tick(60_000)
    expect(engine.poll).not.toHaveBeenCalled()
  })

  it('keeps the code, and the wait, across a remount', async () => {
    const provider = own(copilot)
    await render(provider)
    await act(async () => button(/^Open GitHub/).click())
    act(() => root.unmount())
    root = createRoot(container)
    await render(provider)
    expect(engine.start).toHaveBeenCalledTimes(1)
    expect(container.textContent).toContain(CODE)
    expect(phase()).toBe('waiting')
    await tick(5_000)
    expect(engine.poll).toHaveBeenCalledTimes(1)
  })

  it('stops its timers and checks when it goes away', async () => {
    await render(own(copilot))
    await act(async () => button(/^Open GitHub/).click())
    act(() => root.unmount())
    root = createRoot(container)
    await tick(60_000)
    expect(engine.poll).not.toHaveBeenCalled()
  })

  it('asks before adding a worker that is not running', async () => {
    await render(own(copilot), { installed: false })
    expect(phase()).toBe('idle')
    expect(container.textContent).toContain('provider-github-copilot')
    expect(engine.start).not.toHaveBeenCalled()
    await act(async () => button(/Sign in with GitHub/).click())
    expect(engine.start).toHaveBeenCalledTimes(1)
    expect(phase()).toBe('code')
  })

  it('leaves out its own heading where the provider row already has one', async () => {
    await render(own(copilot), { heading: false })
    expect(container.textContent).not.toContain('Sign in with GitHub')
    expect(container.textContent).toContain('Open GitHub')
  })
})

describe('ProviderSignIn', () => {
  it('is the device sign-in for a provider whose worker registers one', async () => {
    engine.discovered = [copilot]
    await act(async () =>
      root.render(<ProviderSignIn providerId="github-copilot" />),
    )
    expect(container.textContent).toContain('Sign in with GitHub')
    expect(container.textContent).toContain(CODE)
  })

  it('is the device sign-in for Codex too, once its worker registers it', async () => {
    engine.discovered = [codex]
    await act(async () =>
      root.render(<ProviderSignIn providerId="openai-codex" />),
    )
    expect(container.textContent).toContain('Sign in with ChatGPT')
  })

  it('shows the CLI sign-in for a subscription provider without one', async () => {
    engine.scan = [
      {
        id: 'claude-code',
        name: 'Claude Code',
        installed: true,
        signed_in: true,
        provider_worker: 'provider-claude-code',
      },
    ]
    await act(async () =>
      root.render(<ProviderSignIn providerId="claude-code" />),
    )
    expect(container.textContent).toContain('Signed in')
    expect(container.textContent).toContain('Uses your Claude Code sign-in')
    expect(engine.start).not.toHaveBeenCalled()
  })
})
