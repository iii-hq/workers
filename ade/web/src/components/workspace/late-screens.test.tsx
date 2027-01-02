// @vitest-environment jsdom

import { act, useEffect, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { lateCode } from '@/lib/late-code'
import {
  onboardingWizardAvailable,
  onOnboardingWizardRequest,
  requestOnboardingWizard,
} from '@/lib/onboarding/open'
import {
  SettingsScreen,
  SetupWizard,
  TracesScreen,
  WorkersScreen,
} from './late-screens'

const reload = vi.hoisted(() => ({
  ifStale: vi.fn(async () => undefined),
  toRetry: vi.fn(async () => undefined),
}))
vi.mock('@/lib/reload-on-stale-chunk', () => ({
  handlingFailure: (load: () => Promise<unknown>) => load(),
  reloadIfStale: reload.ifStale,
  reloadToRetry: reload.toRetry,
}))

/** One import of a screen's file, answered by the test. */
interface Request {
  arrive: () => void
  fail: () => void
}
let requests: Request[] = []

function late<Module extends object>(module: Module) {
  return lateCode(
    () =>
      new Promise<Module>((resolve, reject) => {
        requests.push({
          arrive: () => resolve(module),
          fail: () => reject(new TypeError('Failed to fetch')),
        })
      }),
  )
}

/** Listens as the real host does. */
function Wizard() {
  const [step, setStep] = useState<string>()
  useEffect(() => onOnboardingWizardRequest((next) => setStep(next)), [])
  return <main>setup {step ?? 'closed'}</main>
}

const coldScreens = () => ({
  tracesCode: late({ TracesV2: () => <main>the traces</main> }),
  workersCode: late({ Workers: () => <main>the workers</main> }),
  settingsCode: late({
    ConfigurationOverlay: () => <main>the settings</main>,
  }),
  setupWizardCode: late({ OnboardingWizardHost: Wizard }),
})

// Loaded code stays for as long as its holder does: a new set for each test.
let code: ReturnType<typeof coldScreens>
vi.mock('@/lib/screen-code', () => ({
  tracesCode: { useCode: () => code.tracesCode.useCode() },
  workersCode: { useCode: () => code.workersCode.useCode() },
  settingsCode: { useCode: () => code.settingsCode.useCode() },
  setupWizardCode: { useCode: () => code.setupWizardCode.useCode() },
}))

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  requests = []
  code = coldScreens()
  reload.ifStale.mockClear()
  reload.toRetry.mockClear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const settle = (update: () => void) => act(async () => update())
const button = (label: string) =>
  [...document.querySelectorAll('button')].find(
    (candidate) =>
      candidate.textContent === label ||
      candidate.getAttribute('aria-label') === label,
  )
const settings = (onClose = () => {}) => (
  <SettingsScreen
    theme="light"
    onThemeChange={() => {}}
    onDirtyChange={() => {}}
    tryNavigate={() => true}
    onClose={onClose}
  />
)

describe('a screen whose code comes late', () => {
  beforeEach(() => vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true))

  it('has its name and its close button until the page takes over', async () => {
    const close = vi.fn()
    await settle(() => root.render(<TracesScreen onRequestClose={close} />))
    expect(host.querySelector('h1')?.textContent).toBe('Traces')
    await settle(() => button('close panel')?.click())
    expect(close).toHaveBeenCalledTimes(1)

    await settle(() => requests[0].arrive())
    expect(host.textContent).toBe('the traces')
  })

  it('shows at once when a preload got the code first', async () => {
    const loading = code.tracesCode.preload()
    requests[0].arrive()
    await loading
    // Not awaited: the first render already has the page.
    act(() => root.render(<TracesScreen />))
    expect(host.textContent).toBe('the traces')
    expect(requests).toHaveLength(1)
  })

  it('says when the code cannot be loaded, and tries again on request', async () => {
    await settle(() => root.render(<WorkersScreen />))
    await settle(() => requests[0].fail())
    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      'Workers could not be loaded',
    )

    // Chromium answers a second import from memory: only a reload helps.
    await settle(() => button('Try again')?.click())
    await settle(() => requests[1].fail())
    expect(reload.toRetry).toHaveBeenCalledTimes(1)

    // Where the browser does ask again, the page just appears.
    await settle(() => button('Try again')?.click())
    await settle(() => requests[2].arrive())
    expect(host.textContent).toBe('the workers')
  })

  it('stays quiet while the page reloads, and says so when it stays', async () => {
    let stay = () => {}
    reload.ifStale.mockReturnValueOnce(
      new Promise((resolve) => {
        stay = () => resolve(undefined)
      }),
    )
    await settle(() => root.render(<WorkersScreen />))
    await settle(() => requests[0].fail())
    expect(host.querySelector('[role="alert"]')).toBeNull()

    // The browser asked about unsaved work, and the person kept the page.
    await settle(stay)
    expect(host.querySelector('[role="alert"]')).not.toBeNull()
  })

  it('keeps settings out of the way until they can open, and closes a failure', async () => {
    const close = vi.fn()
    await settle(() => root.render(settings(close)))
    expect(document.body.textContent).toBe('')
    await settle(() => requests[0].fail())
    expect(
      document.querySelector('[role="alertdialog"]')?.textContent,
    ).toContain('Settings could not be loaded')
    await settle(() => button('Close')?.click())
    expect(close).toHaveBeenCalledTimes(1)
  })

  it('mentions a failed setup wizard only to somebody who asks for it', async () => {
    await settle(() => root.render(<SetupWizard />))
    await settle(() => requests[0].fail())
    expect(document.querySelector('[role="alertdialog"]')).toBeNull()
    await settle(() => requestOnboardingWizard('models'))
    expect(
      document.querySelector('[role="alertdialog"]')?.textContent,
    ).toContain('Setup could not be loaded')

    // Trying again leads where the person wanted to go.
    await settle(() => button('Try again')?.click())
    await settle(() => requests[1].arrive())
    expect(document.querySelector('[role="alertdialog"]')).toBeNull()
    expect(host.textContent).toBe('setup models')
  })

  it('offers setup before its code is here, and opens it then', async () => {
    await settle(() => root.render(<SetupWizard />))
    expect(onboardingWizardAvailable()).toBe(true)
    await settle(() => requestOnboardingWizard('browser'))
    expect(host.textContent).toBe('')
    await settle(() => requests[0].arrive())
    expect(host.textContent).toBe('setup browser')
  })
})

it('shows a screen with the update that brings its code, on no timer', async () => {
  // React holds a Suspense reveal back with a timer, and `act` skips it: this
  // runs without either, so what waits for one never shows.
  vi.useFakeTimers({ toFake: ['setTimeout'] })
  const turns = async () => {
    for (let i = 0; i < 20; i += 1)
      await new Promise((resolve) => setImmediate(resolve))
  }
  root.render(<TracesScreen />)
  await turns()
  expect(host.querySelector('h1')?.textContent).toBe('Traces')
  requests[0].arrive()
  await turns()
  expect(host.textContent).toBe('the traces')
})
